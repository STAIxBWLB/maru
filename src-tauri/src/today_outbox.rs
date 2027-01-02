// Maru Today — Google Tasks + Google Calendar integration outbox.
//
// Every provider mutation is first recorded durably as JSON in
// `<work>/.maru/today/outbox/<id>.json`, then drained by shelling out to the
// user's `gws` CLI (same spawn conventions as gmail_gws.rs: explicit override
// → PATH probe, augmented PATH, stdout/stderr capture, auth classification).
//
// Crash-recovery semantics:
// - `prepared`: written BEFORE the local task mutation. On recovery, a
//   prepared record whose task note shows the local mutation landed (op-
//   aware: complete → note done, reopen → note no longer done, delete →
//   note gone) is marked `ready` (sync is still owed); otherwise it is
//   dropped (the mutation never happened, so nothing to sync).
// - `syncing`: set while a gws call is in flight. A crash leaves it behind, and
//   only a process that sees that nobody sends (`send_lock`) recovers it;
//   legacy markerless records recover as `ready`. A provider-outcome marker
//   recovers as `authBlocked`, requiring explicit reconciliation/retry.
// - `retryNeeded`: retried once `nextRetryAt <= now` on the backoff schedule
//   1, 5, 15, 60 minutes, then hourly.
// - `authBlocked`: skipped by drain until `task_integrations_retry` requeues.
//
// Calendar ops (`calendarUpsert` / `calendarDelete`, enqueued by
// `calendar_sync.rs`) ride the same records: `google_task_id` holds the
// provider EVENT id, `calendar_id` the destination calendar and `calendar`
// the event body. Insert → id persisted on the record → `calendarEventId`
// written back to the note → ledger updated → `synced`, so a crash anywhere
// in that chain retries as a patch instead of a second insert.

mod send_gate;
mod send_lock;

use send_gate::Decision;
pub(crate) use send_gate::{
    insert_outcome, link_conflict, link_of, may_be_same_note, note_to_send, replace_note, run_gws,
    without_request, InsertGuard, InsertOutcome,
};
pub(crate) use send_lock::announced as announced_send_lock;

use crate::atask_lock::AtaskWorkspaceLock;
use crate::atomic_file::{
    with_path_transactions, write_atomic, PathTransactionLease, PathTransactionParent,
    PathTransactionRequest,
};
use std::sync::{Arc, Mutex, Weak};

// Ownership inside this process while a provider call runs; `send_lock` tells the
// other processes. No domain or path guard spans the subprocess; dead weak entries
// are crash/unwind recoverable.
static ACTIVE_OUTBOX: Mutex<Vec<(PathBuf, Weak<()>)>> = Mutex::new(Vec::new());
// Persisted lastError prefixes, using existing schema fields. Plan26 must show
// "외부 처리 결과 확인 필요" instead of an authentication label for either prefix.
// An outcome-unknown Upsert without a provider ID must never offer ordinary retry.
pub(crate) const PROVIDER_OUTCOME_UNKNOWN: &str = "provider_outcome_unknown:";
/// Older versions stored this when they were about to make a missing item again.
const UPSERT_RECREATING: &str = "upsert_task_missing_recreating";
/// The task list of a request that names none.
const DEFAULT_TASK_LIST: &str = "@default";
const PROVIDER_LOCAL_COMMIT_FAILED: &str = "provider_succeeded_local_commit_failed:";

/// RAII owns only a process-local reservation, never a filesystem/domain lock.
/// Remove the exact owner on every return and unwind so keys are immediately reusable.
struct OutboxFlight(Arc<()>);
impl Drop for OutboxFlight {
    fn drop(&mut self) {
        ACTIVE_OUTBOX
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .retain(|(_, owner)| owner.as_ptr() != Arc::as_ptr(&self.0));
    }
}

use crate::cli_path::{augmented_path, is_executable, resolve_program};
use crate::frontmatter::{update_frontmatter_content, FrontmatterValue};
use crate::gmail_gws::{classify_gws_auth_state, without_gws_banner, GWS_SILENT_HINT};
use crate::today_store::today_dir;
use crate::vault::{normalize_existing_dir, parse_frontmatter};
use crate::vault_list::{assert_maru_can_write, WorkspaceWriteAction};
use crate::win_process::NoWindow;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum OutboxOp {
    Complete,
    Reopen,
    Delete,
    /// Create-or-update the provider task from the note (web-originated).
    /// Unlike the other ops it carries a `payload` and, on creation, writes
    /// the returned id back into the note's frontmatter.
    Upsert,
    /// Create-or-update the Google Calendar event mirroring a timed note
    /// (`calendar_sync.rs`). `google_task_id` is the event id; empty = insert.
    CalendarUpsert,
    /// Delete the Google Calendar event of a note whose times were removed,
    /// or that was deleted/cancelled; clears the note backref on success.
    CalendarDelete,
}

impl OutboxOp {
    /// Ops that create a provider object when the record has no id yet, and
    /// therefore persist the returned id before anything else.
    pub(crate) fn creates_remote(self) -> bool {
        matches!(self, OutboxOp::Upsert | OutboxOp::CalendarUpsert)
    }

    pub(crate) fn is_calendar(self) -> bool {
        matches!(self, OutboxOp::CalendarUpsert | OutboxOp::CalendarDelete)
    }
}

/// Calendar event body for a `CalendarUpsert`, snapshotted from the note when
/// the record is enqueued. Also the reconcile fingerprint: a note whose
/// payload equals the ledger's is unchanged.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarPayload {
    pub summary: String,
    pub start_iso: String,
    pub end_iso: String,
    pub time_zone: String,
}

/// Provider-task fields for an `Upsert`, snapshotted from the note when the
/// record is enqueued so the drain never has to re-read the file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpsertPayload {
    pub title: String,
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum OutboxStatus {
    Prepared,
    Ready,
    Syncing,
    Synced,
    RetryNeeded,
    AuthBlocked,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OutboxRecord {
    pub id: String,
    pub op: OutboxOp,
    pub task_path: String,
    /// Provider task id. Empty only for an `Upsert` that has not created the
    /// task yet — the drain then inserts and fills this in before marking the
    /// record synced, so a retry patches instead of inserting twice.
    pub google_task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub google_task_list_id: Option<String>,
    /// `Upsert` only: the fields to send to the provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<UpsertPayload>,
    /// Calendar ops only: destination calendar id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar_id: Option<String>,
    /// `CalendarUpsert` only: the event body to send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar: Option<CalendarPayload>,
    pub status: OutboxStatus,
    /// Id of the `maru.web-task-action.v1` receipt this record was created
    /// from (`web_actions.rs`). Present only for web-originated ops; it is
    /// how a replayed receipt is recognized as already applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_action_id: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_retry_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// The new ID of this insert still has to be written into the note. Absent
    /// in records of older versions, see `send_gate::link_pending`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_pending: Option<bool>,
    /// The note this insert was sent from. It says that the insert was sent once,
    /// and holds a second one while the result is unknown. It never leads to a note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_from: Option<String>,
    /// Whether a repair changed the list since the last call of this upsert, so
    /// that `last_error` is about another list. Absent before the first call and
    /// in records of older versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_repaired: Option<bool>,
    pub created_at: String,
    pub updated_at: String,
    /// Canonical identity returned to the UI only. It is never persisted in
    /// the durable JSON record, so a rendered revision cannot become mutable
    /// outbox state by accident.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub record_revision: Option<String>,
    /// Computed on read for `AuthBlocked` records only: whether the saved error
    /// is a sign-in failure. Wire-only like `record_revision`.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub sign_in_required: Option<bool>,
    /// Computed on read: Google refused the task list in the last answer.
    /// Wire-only like `record_revision`.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub task_list_refused: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DrainOutcome {
    /// Records of this run that are done, will be tried again, and wait for the
    /// person.
    pub drained: usize,
    pub failed: usize,
    pub blocked: usize,
    /// At least one request blocked in this run failed on sign-in.
    #[serde(default)]
    pub sign_in_required: bool,
    /// Inserts of this run whose result nobody knows, included in `blocked`.
    #[serde(default)]
    pub unconfirmed: usize,
    /// What Google confirmed, also when Maru could not store the answer.
    #[serde(skip)]
    pub sent: SentCounts,
    /// Requests that this run ended, so no note waits for them any more.
    #[serde(skip)]
    pub ended: Vec<String>,
    /// The requests as this run read them, after the recovery at its start.
    #[serde(skip)]
    pub read: Vec<OutboxRecord>,
    /// New items Google refused for good. Their records are gone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<RefusedInsert>,
    /// Every other request that this run did not finish. The only source of
    /// what happened to it: a receipt evidence error or the hold of a chosen row
    /// is not in its last_error, because persisting it would change the exact
    /// record that a later replay or repair must verify.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unfinished: Vec<UnfinishedRequest>,
    /// What stopped the run after it had started on its requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Why this run could not use the send lock. The reason of each request that it
    /// held for that contains this text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_problem: Option<String>,
    /// The person chose the rows of this run, so a hold writes none of them.
    #[serde(skip)]
    chosen: bool,
    /// Google refused the sign-in of the last request, and Maru could not store that.
    #[serde(skip)]
    sign_in_not_stored: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RefusedInsert {
    pub rel_path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UnfinishedState {
    /// It waits for the person.
    Held,
    /// It is tried again.
    Failed,
    /// The run stopped before it, or it needs a gws that is missing.
    NotSent,
}

impl UnfinishedState {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Failed => "failed",
            Self::NotSent => "not sent",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnfinishedRequest {
    pub id: String,
    pub rel_path: String,
    pub state: UnfinishedState,
    pub reason: String,
    pub sign_in_required: bool,
    /// Another sync had the request, so its row says more about it than this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub other_sync: bool,
    /// The row as the run left it, if it could be read. The run's own later writes
    /// carry its start time. A row that differs was changed by something else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub attempts: u32,
}

impl DrainOutcome {
    fn leave(&mut self, record: &OutboxRecord, state: UnfinishedState, reason: String) {
        self.unfinished.push(UnfinishedRequest {
            id: record.id.clone(),
            rel_path: record.task_path.clone(),
            state,
            other_sync: reason == OTHER_SYNC,
            reason,
            sign_in_required: false,
            updated_at: Some(record.updated_at.clone()),
            attempts: record.attempts,
        });
    }

    /// An error replaces the outcome, so it also names the rows that ended
    /// before it. The row that raised it and those after it only repeat it.
    pub(crate) fn named_in(&self, error: String) -> String {
        let refused = self
            .refused
            .iter()
            .map(|row| ("refused", &row.rel_path, &row.reason));
        self.unfinished
            .iter()
            .filter(|row| row.state != UnfinishedState::NotSent && row.reason != error)
            .map(|row| (row.state.label(), &row.rel_path, &row.reason))
            .chain(refused)
            .fold(error.clone(), |text, (label, rel_path, reason)| {
                format!("{text}\n{label}: {rel_path}: {reason}")
            })
    }

    #[cfg(test)]
    pub(crate) fn reason_of(&self, id: &str) -> Option<&String> {
        let row = self.unfinished.iter().find(|row| row.id == id);
        row.map(|row| &row.reason)
    }
}

/// Changes that Google confirmed in one run.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SentCounts {
    pub inserts: usize,
    pub patches: usize,
    pub deletes: usize,
}

impl SentCounts {
    fn add(&mut self, op: OutboxOp, inserted: bool) {
        *match op {
            _ if op.creates_remote() && inserted => &mut self.inserts,
            OutboxOp::Delete | OutboxOp::CalendarDelete => &mut self.deletes,
            _ => &mut self.patches,
        } += 1;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RetryOutcome {
    pub requeued: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OutboxRecovery {
    pub recovered: usize,
    pub dropped: usize,
}

// --- Storage ----------------------------------------------------------------

pub(crate) fn outbox_dir_for(work: &Path) -> PathBuf {
    today_dir(work).join("outbox")
}

fn record_path(work: &Path, id: &str) -> PathBuf {
    outbox_dir_for(work).join(format!("{id}.json"))
}

fn validate_record_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err("outbox record id is invalid".to_string());
    }
    Ok(())
}

/// These folders and the symlinks in them.
fn with_symlinks(roots: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut paths = roots.to_vec();
    for root in roots {
        if root.is_dir() {
            for entry in walkdir::WalkDir::new(root).follow_links(true) {
                let entry = entry.map_err(|err| format!("Cannot inspect outbox paths: {err}"))?;
                if entry.path_is_symlink() {
                    paths.push(entry.into_path());
                }
            }
        }
    }
    Ok(paths)
}

/// Complete local mutation set, including symlink endpoints. Recovery reads task
/// state; provider completion may write it and append a Today event.
fn outbox_transaction_request(work: &Path) -> Result<PathTransactionRequest, String> {
    transaction_request_with(work, None)
}

/// The same with the note that a call was made for, which may have moved or lost
/// its link since.
fn transaction_request_with(
    work: &Path,
    sent: Option<&str>,
) -> Result<PathTransactionRequest, String> {
    let mut paths = with_symlinks(&[today_dir(work), work.join("tasks")])?;
    let records = list_records(work)?;
    let guard = InsertGuard::new(work, &records);
    for rel in records
        .iter()
        .flat_map(send_gate::recorded_paths)
        .chain(guard.own_notes())
        .chain(sent)
    {
        paths.push(crate::vault::resolve_inside_vault(
            &work.to_string_lossy(),
            rel,
        )?);
    }
    paths.extend(crate::vault_guard::managed_versions(&paths)?);
    paths.extend(send_lock::announced(work));
    PathTransactionRequest::new(paths)?
        .require_parent(work)?
        .with_workspace_registry()
}

/// Read one exact outbox record for a guarded operation. Unlike `list_records`,
/// malformed JSON is an error rather than an entry silently omitted from a UI
/// listing.
pub(crate) fn read_record(work: &Path, id: &str) -> Result<OutboxRecord, String> {
    validate_record_id(id)?;
    let raw = fs::read_to_string(record_path(work, id))
        .map_err(|err| format!("Cannot read outbox record: {err}"))?;
    let mut record = serde_json::from_str::<OutboxRecord>(&raw)
        .map_err(|err| format!("Cannot parse outbox record: {err}"))?;
    if record.id != id {
        return Err("outbox record identity does not match its file".to_string());
    }
    fill_wire_fields(&mut record);
    Ok(record)
}

/// Google refused the task list of this request, in its own answer. The words of
/// Maru can name a note or a path that says the same.
fn task_list_refused(record: &OutboxRecord) -> bool {
    let answer = send_gate::answer_in(record.last_error.as_deref().unwrap_or_default());
    // The repair sends the insert again, so an unknown one never qualifies.
    !send_gate::insert_unconfirmed(record)
        && crate::gmail_gws::gws_error(answer).is_some_and(|(_, message, _)| {
            let message = message.to_lowercase();
            ["task list", "tasklist"].iter().any(|list| {
                message.contains(&format!("invalid {list}"))
                    || message.contains(&format!("{list} not found"))
            })
        })
}

/// Whether the task list of this request can be repaired. One refusal allows one
/// repair. A record of an older version does not say if it was repaired since, so
/// it needs a new answer of Google first.
pub(crate) fn has_unusable_task_list_linkage(record: &OutboxRecord) -> bool {
    record.list_repaired == Some(false) && task_list_refused(record)
}

pub(crate) fn write_record(work: &Path, record: &OutboxRecord) -> Result<(), String> {
    let mut stored = record.clone();
    stored.record_revision = None;
    stored.sign_in_required = None;
    stored.task_list_refused = None;
    let json = serde_json::to_string_pretty(&stored)
        .map_err(|err| format!("Cannot serialize outbox record: {err}"))?;
    write_atomic(&record_path(work, &record.id), json.as_bytes())
}

/// Stable identity for an outbox record as rendered to Today. The transient
/// wire-only field is excluded so the revision describes only durable state.
pub(crate) fn record_revision(record: &OutboxRecord) -> String {
    let mut stable = record.clone();
    stable.record_revision = None;
    stable.sign_in_required = None;
    stable.task_list_refused = None;
    // Older versions stored no field for "nothing is owed".
    stable.link_pending = stable.link_pending.filter(|pending| *pending);
    let json = serde_json::to_string(&stable).expect("OutboxRecord must serialize");
    crate::document::revision_for(&json)
}

fn fill_wire_fields(record: &mut OutboxRecord) {
    record.record_revision = Some(record_revision(record));
    record.sign_in_required = (record.status == OutboxStatus::AuthBlocked).then(|| {
        needs_sign_in(send_gate::answer_in(
            record.last_error.as_deref().unwrap_or_default(),
        ))
    });
    record.task_list_refused = task_list_refused(record).then_some(true);
}

/// The stored requests, and the files of the outbox that cannot be read.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OutboxListing {
    pub records: Vec<OutboxRecord>,
    pub unreadable: Vec<UnreadableRequest>,
    /// Why Maru cannot tell if the `syncing` rows are still being sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableRequest {
    pub file: String,
    pub reason: String,
}

pub(crate) fn list_records(work: &Path) -> Result<Vec<OutboxRecord>, String> {
    #[cfg(test)]
    send_gate::OUTBOX_READS.with(|reads| reads.set(reads.get() + 1));
    let paths = fs::read_dir(outbox_dir_for(work)).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .filter_map(|entry| Some(entry.ok()?.path()))
                .collect()
        },
    );
    Ok(records_in(paths).records)
}

/// `list_records` for a caller that must not take a folder it cannot list for a
/// shorter list. It also names the files that hold a request but cannot be read.
pub(crate) fn list_all_records(work: &Path) -> Result<OutboxListing, String> {
    #[cfg(test)]
    send_gate::OUTBOX_READS.with(|reads| reads.set(reads.get() + 1));
    let dir = outbox_dir_for(work);
    match fs::read_dir(&dir).and_then(all_listed) {
        Ok(entries) => Ok(records_in(
            entries.iter().map(fs::DirEntry::path).collect(),
        )),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Ok(OutboxListing::default())
        }
        Err(err) => Err(format!(
            "Cannot read the outbox {}: {err}. Restore the folder or its permissions, then open Today again",
            dir.display()
        )),
    }
}

/// The entries, unless one cannot be listed. One that is gone by now is no
/// failure.
fn all_listed<T>(entries: impl Iterator<Item = std::io::Result<T>>) -> std::io::Result<Vec<T>> {
    entries
        .filter(|entry| !matches!(entry, Err(err) if err.kind() == std::io::ErrorKind::NotFound))
        .collect()
}

fn records_in(paths: Vec<PathBuf>) -> OutboxListing {
    let mut listing = OutboxListing::default();
    for path in paths {
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let raw = match fs::read_to_string(&path) {
            Ok(raw) => Ok(raw),
            // A sync ended this request after the folder was listed. A link to a
            // file that is gone is still in the folder.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => {
                continue;
            }
            Err(err) => Err(err.to_string()),
        };
        match raw.and_then(|raw| serde_json::from_str(&raw).map_err(|err| err.to_string())) {
            Ok(mut record) => {
                fill_wire_fields(&mut record);
                listing.records.push(record);
            }
            Err(reason) => listing.unreadable.push(UnreadableRequest {
                file: path.to_string_lossy().into_owned(),
                reason,
            }),
        }
    }
    listing.records.sort_by(|a, b| a.id.cmp(&b.id));
    listing.unreadable.sort_by(|a, b| a.file.cmp(&b.file));
    listing
}

/// The record content `enqueue_record` writes, everything except the
/// workspace and the timestamp it stamps the record with. Bundled to keep
/// the function's argument count under clippy's threshold.
pub(crate) struct OutboxRecordDraft {
    pub op: OutboxOp,
    pub task_path: String,
    pub google_task_id: String,
    pub google_task_list_id: Option<String>,
    pub payload: Option<UpsertPayload>,
    pub status: OutboxStatus,
    pub web_action_id: Option<String>,
    pub calendar_id: Option<String>,
    pub calendar: Option<CalendarPayload>,
}

/// Persist a new outbox record. Written BEFORE the local mutation when
/// `status` is `Prepared` (see crash-recovery semantics in the module docs).
pub(crate) fn enqueue_record(
    work: &Path,
    draft: OutboxRecordDraft,
    now_iso: &str,
) -> Result<OutboxRecord, String> {
    let workspace = AtaskWorkspaceLock::acquire(work)?;
    enqueue_record_locked(&workspace, work, draft, now_iso)
}

pub(crate) fn enqueue_record_locked(
    workspace: &AtaskWorkspaceLock,
    work: &Path,
    draft: OutboxRecordDraft,
    now_iso: &str,
) -> Result<OutboxRecord, String> {
    workspace.ensure_workspace(&normalize_existing_dir(&work.to_string_lossy())?)?;
    // A new record is the only write, so the notes are not read for each draft.
    let request = PathTransactionRequest::new(with_symlinks(&[today_dir(work)])?)?
        .require_parent(work)?
        .with_workspace_registry()?;
    with_path_transactions(request, |lease| {
        enqueue_record_in_transaction(lease, work, draft, now_iso)
    })
}

pub(crate) fn enqueue_record_in_transaction(
    lease: &PathTransactionLease,
    work: &Path,
    draft: OutboxRecordDraft,
    now_iso: &str,
) -> Result<OutboxRecord, String> {
    lease.ensure_covered([outbox_dir_for(work)])?;
    lease.ensure_workspace_registry()?;
    lease.before_effect()?;
    assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Modify)?;
    let record = new_record(draft, now_iso);
    write_record_in_transaction(lease, work, &record)?;
    Ok(record)
}

// Allocate the exact record before writing it so a web action can journal
// its expected identity and payload before the first durable effect.
pub(crate) fn new_record(draft: OutboxRecordDraft, now_iso: &str) -> OutboxRecord {
    let OutboxRecordDraft {
        op,
        task_path,
        google_task_id,
        google_task_list_id,
        payload,
        status,
        web_action_id,
        calendar_id,
        calendar,
    } = draft;
    let stamp = now_iso.replace(|c: char| !c.is_ascii_alphanumeric(), "");
    let unique = &uuid::Uuid::new_v4().simple().to_string()[..8];
    OutboxRecord {
        id: format!("{stamp}-{unique}"),
        op,
        task_path,
        google_task_id,
        google_task_list_id,
        payload,
        calendar_id,
        calendar,
        status,
        web_action_id,
        attempts: 0,
        next_retry_at: None,
        last_error: None,
        link_pending: Some(false),
        list_repaired: None,
        sent_from: None,
        created_at: now_iso.to_string(),
        updated_at: now_iso.to_string(),
        record_revision: None,
        sign_in_required: None,
        task_list_refused: None,
    }
}

pub(crate) fn write_record_in_transaction(
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
) -> Result<(), String> {
    validate_record_id(&record.id)?;
    lease.ensure_covered([record_path(work, &record.id)])?;
    lease.ensure_workspace_registry()?;
    lease.before_effect()?;
    assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Modify)?;
    write_record(work, record)
}

#[allow(dead_code)] // Retained synchronous internal entry for independent callers.
pub(crate) fn set_record_status(
    work: &Path,
    record: &mut OutboxRecord,
    status: OutboxStatus,
    now_iso: &str,
) -> Result<(), String> {
    let _workspace = AtaskWorkspaceLock::acquire(work)?;
    with_path_transactions(outbox_transaction_request(work)?, |lease| {
        let current = read_record(work, &record.id)?;
        if record_revision(&current) != record_revision(record) {
            return Err("outbox_record_changed: retry the operation".into());
        }
        set_record_status_in_transaction(lease, work, record, status, now_iso)
    })
}

pub(crate) fn set_record_status_in_transaction(
    lease: &PathTransactionLease,
    work: &Path,
    record: &mut OutboxRecord,
    status: OutboxStatus,
    now_iso: &str,
) -> Result<(), String> {
    if record.status == OutboxStatus::Prepared && record.link_pending.is_none() {
        // Nothing has sent it, and its times stop showing that here.
        record.link_pending = Some(false);
    }
    record.status = status;
    record.updated_at = now_iso.to_string();
    write_record_in_transaction(lease, work, record)
}

/// True when Google has or may soon have a completion of this item, so that an
/// undo must follow it there: one was sent, one is being sent now, or a file that
/// cannot be read may be one. A reopen too many changes nothing at Google.
pub(crate) fn reopen_has_to_follow(work: &Path, google_task_id: &str) -> Result<bool, String> {
    let listing = list_all_records(work)?;
    Ok(!listing.unreadable.is_empty()
        || listing.records.iter().any(|record| {
            record.op == OutboxOp::Complete
                && matches!(record.status, OutboxStatus::Synced | OutboxStatus::Syncing)
                && record.google_task_id == google_task_id
        }))
}

pub(crate) fn belongs_to_web_action(record: &OutboxRecord, id: &str) -> bool {
    record.web_action_id.as_deref().is_some_and(|saved| {
        saved == id || uuid::Uuid::parse_str(saved).is_ok_and(|parsed| parsed.to_string() == id)
    })
}

/// A best-effort UI listing cannot establish that no prior effect exists.
pub(crate) fn web_action_record(work: &Path, id: &str) -> Result<Option<OutboxRecord>, String> {
    let files = match fs::read_dir(outbox_dir_for(work)) {
        Ok(files) => files,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(format!(
                "Cannot list the outbox: {e}. Check its permissions"
            ))
        }
    };
    let mut found = None;
    for entry in files {
        let file =
            entry.map_err(|e| format!("Cannot read an outbox entry: {e}. Inspect the outbox"))?;
        let path = file.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if !file.file_type().is_ok_and(|kind| kind.is_file()) {
            return Err("Expected a regular outbox file. Inspect the outbox".into());
        }
        let key = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("Invalid outbox filename. Inspect the outbox")?;
        let record = read_record(work, key)?;
        if belongs_to_web_action(&record, id) && found.replace(record).is_some() {
            return Err(
                "Multiple outbox records use this receipt ID. Review them before retrying".into(),
            );
        }
    }
    Ok(found)
}

/// Only a freshly queued row with no evidence of a provider attempt may
/// be replaced. The caller also proves the original task and provider IDs.
pub(crate) fn unsent_web_record(record: &OutboxRecord) -> bool {
    record.web_action_id.is_some()
        && matches!(record.status, OutboxStatus::Prepared | OutboxStatus::Ready)
        && record.attempts == 0
        && record.last_error.is_none()
        && record.next_retry_at.is_none()
        && record.created_at == record.updated_at
        && DateTime::parse_from_rfc3339(&record.created_at).is_ok()
}

pub(crate) fn discard_unsent_web_record(
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
    clear_intent: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    validate_record_id(&record.id)?;
    let path = record_path(work, &record.id);
    lease.ensure_covered([path.clone()])?;
    lease.ensure_workspace_registry()?;
    lease.before_effect()?;
    assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Modify)?;
    let id = record
        .web_action_id
        .as_deref()
        .ok_or("Missing web action ID. Review the outbox record")?;
    if !unsent_web_record(record) || web_action_record(work, id)?.as_ref() != Some(record) {
        return Err(
            "The unsent outbox record changed. Review the web receipt before retrying".into(),
        );
    }
    clear_intent()?;
    fs::remove_file(path).map_err(|e| {
        format!("Cannot remove the unsent outbox record: {e}. Check outbox permissions and retry")
    })
}

// --- Recovery ----------------------------------------------------------------

/// Reconcile crash-interrupted records. Tolerant by design: callers (e.g.
/// `today_open`) treat a failure here as log-worthy, never fatal.
pub fn recover_outbox(work: &Path) -> Result<OutboxRecovery, String> {
    let workspace = AtaskWorkspaceLock::acquire(work)?;
    with_path_transactions(outbox_transaction_request(work)?, |lease| {
        recover_outbox_in_transaction(&workspace, lease, work, None, &Utc::now().to_rfc3339())
    })
}

pub(crate) fn recover_outbox_in_transaction(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    ids: Option<&[String]>,
    now: &str,
) -> Result<OutboxRecovery, String> {
    admit_recovery(workspace, lease, work)?;
    let (recovery, unchecked) = recover_admitted(lease, work, ids, now);
    match (recovery, unchecked) {
        (Ok(outcome), None) => Ok(outcome),
        (Ok(_), Some(unchecked)) => Err(unchecked),
        (Err(error), unchecked) => Err(with_unchecked(error, unchecked)),
    }
}

/// An error of the run hides nothing about the rows that could not be checked.
fn with_unchecked(error: String, unchecked: Option<String>) -> String {
    match unchecked {
        Some(unchecked) => format!("{error}\n{unchecked}"),
        None => error,
    }
}

/// Every reason to refuse a recovery before it changes a row.
fn admit_recovery(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
) -> Result<(), String> {
    workspace.ensure_workspace(&normalize_existing_dir(&work.to_string_lossy())?)?;
    lease.ensure_covered([outbox_dir_for(work), work.join("tasks")])?;
    lease.ensure_workspace_registry()?;
    lease.before_effect()?;
    assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Modify)
}

/// Only after `admit_recovery`. A failure can leave rows that it saved before.
/// The text beside the result, also beside a failure, tells why `syncing` rows
/// could not be checked; they stay as they are, and every other row is handled.
fn recover_admitted(
    lease: &PathTransactionLease,
    work: &Path,
    ids: Option<&[String]>,
    now: &str,
) -> (Result<OutboxRecovery, String>, Option<String>) {
    // Taken for the first `syncing` row and freed on return, before this run sends.
    let mut nobody_sends = None;
    let recovery = recover_rows(lease, work, ids, now, &mut nobody_sends);
    if recovery.is_err() && nobody_sends.is_none() {
        // It ended before the first `syncing` row, which stays unchecked as well.
        let in_flight = |r: &OutboxRecord| r.status == OutboxStatus::Syncing && is_chosen(ids, r);
        if list_records(work).is_ok_and(|rows| rows.iter().any(in_flight)) {
            nobody_sends = Some(send_lock::nobody_sends(lease, work));
        }
    }
    let unchecked = match nobody_sends {
        None => None,
        Some(Ok(_)) => {
            send_lock::forget(work);
            None
        }
        Some(Err(error)) => {
            let text = send_lock::unchecked(&error);
            send_lock::remember(work, &text, &list_records(work).unwrap_or_default());
            Some(text)
        }
    };
    (recovery, unchecked)
}

fn recover_rows(
    lease: &PathTransactionLease,
    work: &Path,
    ids: Option<&[String]>,
    now: &str,
    nobody_sends: &mut Option<Result<Option<send_lock::SendLock>, String>>,
) -> Result<OutboxRecovery, String> {
    let mut outcome = OutboxRecovery {
        recovered: 0,
        dropped: 0,
    };
    for mut record in list_records(work)?
        .into_iter()
        .filter(|r| is_chosen(ids, r))
    {
        lease.ensure_covered([record_path(work, &record.id)])?;
        match record.status {
            OutboxStatus::Syncing => {
                let key = record_path(work, &record.id)
                    .canonicalize()
                    .map_err(|err| format!("Cannot identify outbox record: {err}"))?;
                let stable = record_path(
                    &normalize_existing_dir(&work.to_string_lossy())?,
                    &record.id,
                );
                let active = ACTIVE_OUTBOX
                    .lock()
                    .map_err(|_| "outbox ownership poisoned")?;
                if active.iter().any(|(path, owner)| {
                    (*path == key || *path == stable) && owner.upgrade().is_some()
                }) {
                    continue;
                }
                drop(active);
                if !matches!(
                    nobody_sends.get_or_insert_with(|| send_lock::nobody_sends(lease, work)),
                    Ok(Some(_))
                ) {
                    continue;
                }
                if !send_gate::outcome_unknown(&record) && send_gate::insert_unconfirmed(&record) {
                    // An older version stored no mark, and `Ready` would hide that
                    // this insert was cut off during its call.
                    record.last_error = Some(send_gate::held_reason(&record));
                }
                let recovered_status = if record
                    .last_error
                    .as_deref()
                    .is_some_and(|error| error.starts_with(PROVIDER_OUTCOME_UNKNOWN))
                {
                    OutboxStatus::AuthBlocked
                } else {
                    OutboxStatus::Ready
                };
                set_record_status_in_transaction(lease, work, &mut record, recovered_status, now)?;
                outcome.recovered += 1;
            }
            // A web note may already say done before desktop acceptance.
            // Only explicit web apply can evaluate the receipt's full intent.
            OutboxStatus::Prepared if record.web_action_id.is_some() => continue,
            OutboxStatus::Prepared => {
                if local_mutation_landed(work, &record) {
                    set_record_status_in_transaction(
                        lease,
                        work,
                        &mut record,
                        OutboxStatus::Ready,
                        now,
                    )?;
                    outcome.recovered += 1;
                } else {
                    fs::remove_file(record_path(work, &record.id))
                        .map_err(|err| format!("Cannot drop prepared outbox record: {err}"))?;
                    outcome.dropped += 1;
                }
            }
            _ => {}
        }
    }
    Ok(outcome)
}

/// Op-aware "did the local mutation land" predicate for prepared records.
/// The record path is the pre-move note path (ready lands before any bucket
/// move), so the note is expected there in every prepared crash window.
fn local_mutation_landed(work: &Path, record: &OutboxRecord) -> bool {
    match record.op {
        OutboxOp::Complete => matches!(
            task_note_status(work, &record.task_path),
            Some(status) if status.eq_ignore_ascii_case("done")
        ),
        OutboxOp::Reopen => matches!(
            task_note_status(work, &record.task_path),
            Some(status) if !status.eq_ignore_ascii_case("done")
        ),
        OutboxOp::Delete => !work.join(&record.task_path).exists(),
        // Upsert records are enqueued `ready` (the web already committed the
        // note), so they never reach recovery as `prepared`; the note simply
        // has to still be there for the op to mean anything.
        OutboxOp::Upsert | OutboxOp::CalendarUpsert => work.join(&record.task_path).exists(),
        // A delete is owed whether or not the note is still there.
        OutboxOp::CalendarDelete => true,
    }
}

fn task_note_status(work: &Path, task_path: &str) -> Option<String> {
    let raw = fs::read_to_string(work.join(task_path)).ok()?;
    let parts = parse_frontmatter(&raw);
    let frontmatter = crate::tasks::yaml_to_json(&parts.meta);
    crate::tasks::string_field(&frontmatter, "status")
}

// --- gws spawning -------------------------------------------------------------

/// `setting` names the field that holds the path for this caller.
pub(crate) fn gws_missing(setting: &str) -> String {
    format!("cli_missing: gws CLI not found. Install it with `brew install googleworkspace-cli`, or set {setting}")
}

pub(crate) fn resolve_gws(override_path: Option<&str>) -> Result<PathBuf, String> {
    if let Some(raw) = override_path {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if is_executable(&candidate) {
                return Ok(candidate);
            }
            return Err(format!(
                "cli_missing: Maru cannot run the configured gws at {trimmed}. Correct or clear \"gws path\" in the Tasks settings, or --gws of `maru calendar-sync`"
            ));
        }
    }
    resolve_program("gws").ok_or_else(|| gws_missing("\"gws path\" in the Tasks settings (for `maru calendar-sync`: add it to PATH or pass --gws)"))
}

/// The reason when the gws that `resolve_gws` found does not start, for example
/// because the interpreter in its first line is missing.
fn gws_not_started(gws: &Path, error: &str) -> String {
    format!(
        "cli_missing: Maru cannot start gws at {} ({}). Reinstall it, or correct \"gws path\" in the Tasks settings (for `maru calendar-sync`: correct --gws or PATH)",
        gws.display(),
        error.trim_start_matches("gws_spawn_failed: "),
    )
}

/// Request body for an `Upsert`: the note's title, a pointer back to the
/// note, and the due date. Same shape the `task-management` skill sends, so
/// the two producers converge on one provider task.
///
/// `due` is the one field that differs between the two verbs. `tasks.patch`
/// leaves an omitted field unchanged, so a note whose due date was cleared
/// would keep its old remote deadline forever; a patch therefore sends an
/// explicit `null`. An insert omits it, because there is nothing to clear.
fn upsert_body(record: &OutboxRecord, clear_missing_due: bool) -> String {
    let Some(payload) = &record.payload else {
        return json!({}).to_string();
    };
    let mut body = json!({ "title": payload.title, "notes": payload.notes });
    match &payload.due {
        Some(due) => body["due"] = json!(due),
        None if clear_missing_due => body["due"] = json!(null),
        None => {}
    }
    body.to_string()
}

/// Calendar event body from the record's `calendar` payload (gws `--json`).
fn calendar_body(record: &OutboxRecord) -> String {
    let Some(payload) = &record.calendar else {
        return json!({}).to_string();
    };
    json!({
        "summary": payload.summary,
        "start": { "dateTime": payload.start_iso, "timeZone": payload.time_zone },
        "end": { "dateTime": payload.end_iso, "timeZone": payload.time_zone },
    })
    .to_string()
}

fn gws_args(record: &OutboxRecord) -> Vec<String> {
    if record.op.is_calendar() {
        let calendar = record.calendar_id.as_deref().unwrap_or_default();
        let event_params =
            json!({ "calendarId": calendar, "eventId": record.google_task_id }).to_string();
        return match record.op {
            OutboxOp::CalendarUpsert if record.google_task_id.is_empty() => vec![
                "calendar".to_string(),
                "events".to_string(),
                "insert".to_string(),
                "--params".to_string(),
                json!({ "calendarId": calendar }).to_string(),
                "--json".to_string(),
                calendar_body(record),
                "--format".to_string(),
                "json".to_string(),
            ],
            OutboxOp::CalendarUpsert => vec![
                "calendar".to_string(),
                "events".to_string(),
                "patch".to_string(),
                "--params".to_string(),
                event_params,
                "--json".to_string(),
                calendar_body(record),
                "--format".to_string(),
                "json".to_string(),
            ],
            _ => vec![
                "calendar".to_string(),
                "events".to_string(),
                "delete".to_string(),
                "--params".to_string(),
                event_params,
                "--format".to_string(),
                "json".to_string(),
            ],
        };
    }
    let list = record
        .google_task_list_id
        .as_deref()
        .unwrap_or(DEFAULT_TASK_LIST);
    let params = json!({ "tasklist": list, "task": record.google_task_id }).to_string();
    match record.op {
        // No provider id yet: create. Otherwise patch in place, so a retry
        // after a crashed insert converges instead of duplicating.
        OutboxOp::Upsert if record.google_task_id.is_empty() => vec![
            "tasks".to_string(),
            "tasks".to_string(),
            "insert".to_string(),
            "--params".to_string(),
            json!({ "tasklist": list }).to_string(),
            "--json".to_string(),
            upsert_body(record, false),
            "--format".to_string(),
            "json".to_string(),
        ],
        OutboxOp::Upsert => vec![
            "tasks".to_string(),
            "tasks".to_string(),
            "patch".to_string(),
            "--params".to_string(),
            params,
            "--json".to_string(),
            upsert_body(record, true),
            "--format".to_string(),
            "json".to_string(),
        ],
        OutboxOp::Complete => vec![
            "tasks".to_string(),
            "tasks".to_string(),
            "patch".to_string(),
            "--params".to_string(),
            params,
            "--json".to_string(),
            json!({ "status": "completed" }).to_string(),
            "--format".to_string(),
            "json".to_string(),
        ],
        OutboxOp::Reopen => vec![
            "tasks".to_string(),
            "tasks".to_string(),
            "patch".to_string(),
            "--params".to_string(),
            params,
            "--json".to_string(),
            json!({ "status": "needsAction" }).to_string(),
            "--format".to_string(),
            "json".to_string(),
        ],
        OutboxOp::Delete => vec![
            "tasks".to_string(),
            "tasks".to_string(),
            "delete".to_string(),
            "--params".to_string(),
            params,
            "--format".to_string(),
            "json".to_string(),
        ],
        OutboxOp::CalendarUpsert | OutboxOp::CalendarDelete => {
            unreachable!("calendar ops are handled above")
        }
    }
}

/// Provider task id from a successful insert response (`{"id": ...}`).
fn task_id_from_stdout(stdout: &[u8]) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_slice(stdout).ok()?;
    parsed
        .get("id")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

/// Write the provider ids back into the note so later completes/reopens can
/// find the task in the right list. Unknown keys, comments, and the body are
/// preserved by the frontmatter editor.
///
/// Both ids matter, and not only on creation: a note that already carried a
/// `googleTaskId` but no `googleTaskListId` was patched against the resolved
/// default list, and unless that list lands in the note a later
/// complete/reopen falls back to `@default` and touches the wrong list.
///
/// A new ID comes with the list or calendar that Google made the item in. For an
/// ID the note already has, only missing keys are filled. The record's payload was snapshotted when the
/// receipt was applied, so the note may have been relinked since; overwriting
/// would replace a newer linkage with a stale one. A note pointing at a
/// different task is a conflict a human has to settle, so it errors rather
/// than picking a winner, and the record stays visible in the sync panel. A
/// patch that owes nothing leaves the file byte-identical.
fn write_back_provider_ids(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    call: &mut OutboxRecord,
) -> Result<(), String> {
    let Some((rel_path, raw)) = send_gate::note_to_link(work, call)? else {
        return Ok(());
    };
    call.task_path = rel_path;
    lease.ensure_covered([work.join(&call.task_path)])?;
    write_back_ids(workspace, lease, work, call, &raw)?;
    send_gate::unmark_answered(workspace, lease, work, call)
}

fn write_back_ids(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    call: &OutboxRecord,
    raw: &str,
) -> Result<(), String> {
    let updated = with_provider_ids(call, raw)?;
    if updated == raw {
        return Ok(());
    }
    send_gate::replace_note(
        workspace,
        lease,
        work,
        call.op,
        &call.task_path,
        raw,
        &updated,
    )
}

/// The note with what it still has to get from the answer to this call.
fn with_provider_ids(record: &OutboxRecord, raw: &str) -> Result<String, String> {
    if record.op.is_calendar() {
        return crate::calendar_sync::with_event_ids(record, raw);
    }
    let (note_task_id, note_list) = send_gate::link_of(record.op, raw);
    let mut updated = without_request(raw, record)?;
    if note_task_id.is_none() {
        updated = update_frontmatter_content(
            &updated,
            "googleTaskId",
            Some(FrontmatterValue::String(record.google_task_id.clone())),
        )?;
    }
    // A new ID comes with the list that has the item, whatever the note names
    // now and in whichever spelling. No list means the default one.
    let list = record.google_task_list_id.clone();
    if note_task_id.is_none() || (note_list.is_none() && list.is_some()) {
        updated = update_frontmatter_content(&updated, "google_task_list_id", None)?;
        updated = update_frontmatter_content(
            &updated,
            "googleTaskListId",
            list.map(FrontmatterValue::String),
        )?;
    }
    Ok(updated)
}

/// An update of an item that has an ID. It still has to land when Google does not
/// have the item, unlike a complete or a delete, so it is never dropped for that.
fn updates_item(record: &OutboxRecord) -> bool {
    record.op.creates_remote() && !record.google_task_id.is_empty()
}

/// Retry backoff in minutes after the n-th failed attempt: 1, 5, 15, 60,
/// then hourly.
fn backoff_minutes(attempts: u32) -> i64 {
    match attempts {
        0 | 1 => 1,
        2 => 5,
        3 => 15,
        _ => 60,
    }
}

/// Whether signing in again is the fix for a saved or returned gws failure. A
/// failed request then waits for the person as `AuthBlocked`; every other one is
/// sent again after a while, except an insert that Google may have made.
/// The reconciliation markers wrap local errors and paths, not a gws failure.
pub(crate) fn needs_sign_in(detail: &str) -> bool {
    !detail.starts_with(PROVIDER_OUTCOME_UNKNOWN)
        && !detail.starts_with(PROVIDER_LOCAL_COMMIT_FAILED)
        && classify_gws_auth_state(detail) == "auth_required"
}

// --- Commands -----------------------------------------------------------------

fn parse_now(now_iso: &str) -> Result<DateTime<chrono::FixedOffset>, String> {
    DateTime::parse_from_rfc3339(now_iso).map_err(|err| format!("now_iso must be RFC3339: {err}"))
}

/// Whether this run is for the record. No IDs means every record.
fn is_chosen(ids: Option<&[String]>, record: &OutboxRecord) -> bool {
    ids.is_none_or(|ids| ids.contains(&record.id))
}

/// A person can send this row now, whatever its next try or sign-in state. A
/// row that Google may have carried out without an ID never qualifies.
fn can_be_chosen(record: &OutboxRecord) -> bool {
    matches!(
        record.status,
        OutboxStatus::RetryNeeded | OutboxStatus::AuthBlocked
    ) && !send_gate::needs_check(record)
}

fn record_due(record: &OutboxRecord, now: DateTime<chrono::FixedOffset>) -> bool {
    if !matches!(
        record.status,
        OutboxStatus::Ready | OutboxStatus::RetryNeeded
    ) {
        return false;
    }
    match &record.next_retry_at {
        None => true,
        Some(at) => DateTime::parse_from_rfc3339(at)
            .map(|retry_at| retry_at <= now)
            .unwrap_or(true),
    }
}

// A missing or unwritable target still needs the existing provider-ID
// retention and backoff logic. Never attach a result to a newly appeared note.
#[derive(PartialEq, Eq)]
enum WriteBackRevision {
    NoWrite,
    Missing,
    Directory,
    Binding(serde_json::Value),
    Note(String),
}

fn write_back_revision(path: &Path, record: &OutboxRecord) -> Result<WriteBackRevision, String> {
    if !record.op.creates_remote() && record.op != OutboxOp::CalendarDelete {
        return Ok(WriteBackRevision::NoWrite);
    }
    if path.is_dir() {
        return Ok(WriteBackRevision::Directory);
    }
    match fs::read_to_string(path) {
        Ok(raw) => {
            // Compare identity, lifecycle and the relevant linkage. Re-read
            // and patch the latest bytes under the workspace lock. When the
            // header is malformed we cannot infer an unchanged binding.
            let parts = parse_frontmatter(&raw);
            if parts.meta.is_empty() && raw.starts_with("---") {
                return Ok(WriteBackRevision::Note(crate::document::revision_for(&raw)));
            }
            let meta = crate::tasks::yaml_to_json(&parts.meta);
            let linkage: &[&str] = if record.op == OutboxOp::Upsert {
                &["googleTaskId", "googleTaskListId"]
            } else {
                &["calendarEventId", "calendarId", "calendar_event_id", "calendar_id"]
            };
            let mut binding = serde_json::Map::new();
            for key in ["id", "taskId", "createdAt", "status"].into_iter().chain(linkage.iter().copied()) {
                if let Some(value) = meta.get(key) {
                    binding.insert(key.to_string(), value.clone());
                }
            }
            Ok(WriteBackRevision::Binding(serde_json::Value::Object(binding)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(WriteBackRevision::Missing),
        Err(e) => Err(format!("Cannot verify task before provider write-back: {e}. Check note permissions and review the sync record")),
    }
}

/// Whether a later sync tries this request without the person: none sends a task
/// request, and each skips one that waits for the sign-in.
fn sync_takes(record: &OutboxRecord) -> bool {
    record.op.is_calendar()
        && (record.status != OutboxStatus::AuthBlocked || send_gate::insert_unconfirmed(record))
}

/// The control in Today that sends this request again. The row of an insert with
/// an unknown result has no Retry.
fn resend_control(record: &OutboxRecord) -> &'static str {
    if send_gate::insert_unconfirmed(record) {
        "Refresh all"
    } else {
        "Retry"
    }
}

/// The advice of `reason` names the control of this request when no later sync
/// tries it. Only the advice: a path in the text may say "next sync" too.
fn name_control(record: &OutboxRecord, mut reason: String) -> String {
    if !sync_takes(record) {
        let next = resend_control(record);
        for lead in ["; the next ", ". The next "] {
            reason = reason.replace(&format!("{lead}sync "), &format!("{lead}{next} "));
        }
    }
    reason
}

/// Put the reason into a record that is not sent, and give its next status.
fn hold(
    guard: &InsertGuard,
    record: &mut OutboxRecord,
    mut reason: String,
    now: DateTime<chrono::FixedOffset>,
) -> OutboxStatus {
    if send_gate::insert_unconfirmed(record) {
        record.last_error = Some(reason);
        return OutboxStatus::AuthBlocked;
    }
    if record.link_pending.is_none() && send_gate::link_pending(record) {
        // Still the only evidence that this record owes its ID.
        reason = format!("write_back_failed: {reason}");
    }
    record.attempts = record.attempts.saturating_add(1);
    let retry_at = now + Duration::minutes(backoff_minutes(record.attempts));
    record.next_retry_at = Some(retry_at.to_rfc3339_opts(SecondsFormat::Secs, true));
    record.last_error = Some(send_gate::held_text(guard, record, reason));
    OutboxStatus::RetryNeeded
}

/// Whether the stored record says all of this already. It is not written again
/// then, so its next try is not put off either.
fn says_the_same(stored: &OutboxRecord, record: &OutboxRecord, status: OutboxStatus) -> bool {
    (stored.status, &stored.last_error, stored.link_pending)
        == (status, &record.last_error, record.link_pending)
}

/// Save a record that is not sent. Its reason is not lost when that fails.
fn store_held(
    lease: &PathTransactionLease,
    work: &Path,
    record: &mut OutboxRecord,
    status: OutboxStatus,
    now_iso: &str,
) -> Result<(), String> {
    let stored = set_record_status_in_transaction(lease, work, record, status, now_iso);
    stored.map_err(|err| match &record.last_error {
        Some(reason) => format!(
            "{reason}\nMaru could not save this state either: {err}. Check the folder {} and its permissions",
            outbox_dir_for(work).display()
        ),
        None => err,
    })
}

/// Hold a row in a run that has no gws. `guard` is the one reading of the run, so
/// this row reads neither the outbox nor the notes again, and a row that says the
/// same already is not written. Returns what `drain_record` does; `None` is a row
/// that its note ends, which `drain_record` has to do.
fn hold_record(
    guard: &InsertGuard,
    work: &Path,
    record: &OutboxRecord,
    now_iso: &str,
    now: DateTime<chrono::FixedOffset>,
    caller_parent: &PathTransactionParent,
    run: &mut DrainOutcome,
) -> Result<Option<(OutboxStatus, Option<OutboxRecord>)>, String> {
    let _workspace = AtaskWorkspaceLock::acquire(work)?;
    crate::vault::resolve_inside_vault(&work.to_string_lossy(), &record.task_path)?;
    let request =
        PathTransactionRequest::new([outbox_dir_for(work), record_path(work, &record.id)])?
            .require_parent(work)?
            .with_workspace_registry()?
            .require_parent_snapshot(caller_parent)?;
    with_path_transactions(request, |lease| {
        lease.before_effect()?;
        assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Modify)?;
        let before = read_record(work, &record.id)?;
        if record_revision(&before) != record_revision(record)
            || before.status == OutboxStatus::Syncing
        {
            return Ok(Some((OutboxStatus::Syncing, None)));
        }
        let mut current = before.clone();
        if current.op.creates_remote() && !send_gate::needs_check(&current) {
            current.link_pending = send_gate::owes_id(guard, &current);
        }
        let reason = match guard.decide(&current) {
            Decision::Send(..) => return Ok(Some((OutboxStatus::Ready, None))),
            Decision::Settle | Decision::WriteBack => return Ok(None),
            Decision::Hold(reason) => reason,
        };
        if run.chosen {
            let reason = name_control(&current, reason);
            run.leave(&current, UnfinishedState::Held, reason);
            return Ok(Some((OutboxStatus::AuthBlocked, None)));
        }
        let status = hold(guard, &mut current, reason, now);
        if says_the_same(&before, &current, status) {
            return Ok(Some((status, Some(before))));
        }
        store_held(lease, work, &mut current, status, now_iso)?;
        Ok(Some((status, Some(current))))
    })
}

/// Process one due record against the provider. Status transitions are
/// persisted before and after the gws call so a crash mid-drain leaves a
/// `syncing` record whose durable outcome marker requires manual recovery.
/// Returns the record as it was saved, for the reason a person is shown.
/// `Ready` means it is untouched: it must be sent and there is no gws.
fn drain_record(
    work: &Path,
    gws_bin: Option<&Path>,
    record: &OutboxRecord,
    now_iso: &str,
    now: DateTime<chrono::FixedOffset>,
    caller_parent: &PathTransactionParent,
    run: &mut DrainOutcome,
) -> Result<(OutboxStatus, Option<OutboxRecord>), String> {
    let workspace = AtaskWorkspaceLock::acquire(work)?;
    let selected_note =
        crate::vault::resolve_inside_vault(&work.to_string_lossy(), &record.task_path)?;
    let alias_for = |path: &Path| -> Result<PathBuf, String> {
        let mut existing = path;
        while !existing.exists() {
            existing = existing.parent().ok_or("Outbox alias parent missing")?;
        }
        let physical = existing
            .canonicalize()
            .map_err(|err| format!("Cannot identify outbox alias: {err}"))?;
        Ok(physical.join(
            path.strip_prefix(existing)
                .map_err(|err| format!("Cannot identify outbox alias suffix: {err}"))?,
        ))
    };
    let selected_alias = alias_for(&selected_note)?;
    let parent = PathTransactionParent::capture(work)?;
    let outbox_parent = PathTransactionParent::capture(&outbox_dir_for(work))?;
    let mut originals = vec![parent.clone(), caller_parent.clone()];
    for path in [
        outbox_dir_for(work),
        work.join(&record.task_path)
            .parent()
            .unwrap_or(work)
            .to_path_buf(),
        today_dir(work).join("events"),
    ] {
        let mut existing = path.as_path();
        while !existing.is_dir() {
            existing = existing.parent().ok_or("Outbox parent missing")?;
        }
        originals.push(PathTransactionParent::capture(existing)?);
    }
    let owner = OutboxFlight(Arc::new(()));
    // Lives until this function returns: before the result is saved, the row still
    // looks interrupted to every other process.
    let mut send_lock = None;
    let claimed = with_path_transactions(
        outbox_transaction_request(work)?.require_parent_snapshot(caller_parent)?,
        |lease| {
            lease.before_effect()?;
            assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Modify)?;
            let mut current = read_record(work, &record.id)?;
            // The same revision as the row the caller selected.
            if record_revision(&current) != record_revision(record)
                || current.status == OutboxStatus::Syncing
                || !(record_due(&current, now) || can_be_chosen(&current) || {
                    let guard = InsertGuard::new(work, std::slice::from_ref(&current));
                    guard.needs_no_call(&current) || guard.reason_changed(&current)
                })
            {
                return Ok(Err((OutboxStatus::Syncing, None)));
            }
            // Both the stable workspace identity and selected physical record
            // identity own this operation, including an alias retarget mid-flight.
            let stable = record_path(work, &current.id);
            let key = stable
                .canonicalize()
                .map_err(|err| format!("Cannot identify outbox record: {err}"))?;
            {
                let active = ACTIVE_OUTBOX
                    .lock()
                    .map_err(|_| "outbox ownership poisoned")?;
                if active.iter().any(|(path, owner)| {
                    (*path == key || *path == stable) && owner.upgrade().is_some()
                }) {
                    return Ok(Err((OutboxStatus::Syncing, None)));
                }
            }
            // Stored before `last_error`, its only evidence in records from
            // older versions, is replaced below. An insert that may exist keeps
            // that evidence, or the check below would take it for a new one.
            if current.op.creates_remote() && !send_gate::needs_check(&current) {
                current.link_pending = send_gate::owes_id(
                    &InsertGuard::new(work, std::slice::from_ref(&current)),
                    &current,
                );
            }
            // Checked before the call; from here on the aliases pinned below count.
            if alias_for(&selected_note)? != selected_alias {
                return Err(
                    "Outbox task alias changed; nothing was sent. Send this request again".into(),
                );
            }
            let mut decision = send_gate::decide(work, &current);
            // The note before and after Maru wrote the line of this request.
            let mut marked = None;
            if matches!(decision, Decision::Send(..)) && gws_bin.is_none() {
                return Ok(Err((OutboxStatus::Ready, None)));
            }
            if matches!(decision, Decision::Send(..)) {
                match send_lock::sending(lease, work) {
                    Ok(lock) => send_lock = Some(lock),
                    Err(error) => {
                        run.lock_problem = Some(error.clone());
                        let later = if sync_takes(&current) {
                            ", or leave this request to a later sync"
                        } else {
                            ""
                        };
                        decision = Decision::Hold(format!(
                            "Nothing was sent. {error}. Then choose {control} in Today{later}",
                            control = resend_control(&current)
                        ));
                    }
                }
            }
            if let Decision::Send(call, raw) = &decision {
                if let Some(reason) = send_gate::note_changed(work, call, raw) {
                    decision = Decision::Hold(reason);
                } else if call.op.creates_remote() && call.google_task_id.is_empty() {
                    lease.ensure_covered([work.join(&call.task_path)])?;
                    // The line is in the note before the record can become Syncing.
                    match send_gate::mark_note(&workspace, lease, work, call, raw) {
                        Ok(written) => marked = written.map(|now| (raw.clone(), now)),
                        Err(reason) => decision = Decision::Hold(reason),
                    }
                } else if let Err(reason) = send_gate::check_answer_writes(&workspace, work, call) {
                    decision = Decision::Hold(reason);
                }
            } else if matches!(decision, Decision::Settle | Decision::WriteBack) {
                if let Err(reason) =
                    send_gate::finish_without_call(&workspace, lease, work, &mut current)
                {
                    decision = Decision::Hold(reason);
                }
            }
            let mut sending = None;
            let held = match decision {
                Decision::Send(call, _) => {
                    sending = Some(*call);
                    None
                }
                Decision::Settle | Decision::WriteBack => {
                    if current.op == OutboxOp::Complete {
                        // Google did not complete this item. With its ID, the row
                        // would let a reopen be queued.
                        current.google_task_id.clear();
                    }
                    current.attempts = 0;
                    current.next_retry_at = None;
                    current.last_error = None;
                    Some(OutboxStatus::Synced)
                }
                // A chosen row keeps its own state, reason and repair; only the
                // caller learns why it was not sent.
                Decision::Hold(reason) if run.chosen => {
                    let reason = name_control(&current, reason);
                    run.leave(&current, UnfinishedState::Held, reason);
                    return Ok(Err((OutboxStatus::AuthBlocked, None)));
                }
                Decision::Hold(reason) => {
                    let guard = InsertGuard::new(work, std::slice::from_ref(record));
                    Some(hold(&guard, &mut current, reason, now))
                }
            };
            if let Some(status) = held {
                if says_the_same(record, &current, status) {
                    return Ok(Err((status, Some(record.clone()))));
                }
                store_held(lease, work, &mut current, status, now_iso)?;
                return Ok(Err((status, Some(current))));
            }
            let mut call = sending.ok_or("Outbox decision missing")?;
            // Only now: a held request must not keep what its note said once.
            current.google_task_id = call.google_task_id.clone();
            current.google_task_list_id = call.google_task_list_id.clone();
            current.list_repaired = (call.op == OutboxOp::Upsert).then_some(false);
            current.calendar_id = call.calendar_id.clone();
            let inserts = call.op.creates_remote() && call.google_task_id.is_empty();
            let sent_note =
                crate::vault::resolve_inside_vault(&work.to_string_lossy(), &call.task_path)?;
            let note_revision = write_back_revision(&sent_note, &call)?;
            if inserts {
                // Only its line leads to the note from now on.
                current.sent_from = Some(call.task_path.clone());
            }
            // Durable before the provider call: even a moved root or revoked
            // policy cannot later turn an unknown result into an automatic insert.
            current.last_error = Some(if inserts {
                send_gate::unknown_insert_text(&current, "")
            } else {
                format!("{PROVIDER_OUTCOME_UNKNOWN} verify the external result before retry")
            });
            set_record_status_in_transaction(
                lease,
                work,
                &mut current,
                OutboxStatus::Syncing,
                now_iso,
            )?;
            call.updated_at = current.updated_at.clone();
            let mut active = ACTIVE_OUTBOX
                .lock()
                .map_err(|_| "outbox ownership poisoned")?;
            active.retain(|(_, owner)| owner.upgrade().is_some());
            active.push((key.clone(), Arc::downgrade(&owner.0)));
            if stable != key {
                active.push((stable, Arc::downgrade(&owner.0)));
            }
            drop(active);
            // Pin the selected commit aliases after our own Syncing write. Atomic
            // replacement can itself replace a record-file symlink; later external
            // retargeting must not redirect this provider result to a different file.
            let mut selected_paths = vec![
                today_dir(work),
                outbox_dir_for(work),
                record_path(work, &current.id),
                selected_note.clone(),
                sent_note,
                today_dir(work)
                    .join("events")
                    .join(format!("{}.jsonl", &now_iso[..7])),
            ];
            for root in [today_dir(work), work.join("tasks")] {
                if root.is_dir() {
                    for entry in walkdir::WalkDir::new(root).follow_links(true) {
                        let entry = entry.map_err(|err| {
                            format!("Cannot inspect selected outbox aliases: {err}")
                        })?;
                        if entry.path_is_symlink() {
                            selected_paths.push(entry.into_path());
                        }
                    }
                }
            }
            let selected_aliases = selected_paths
                .into_iter()
                .map(|path| {
                    let alias = alias_for(&path)?;
                    Ok((path, alias))
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(Ok((current, call, selected_aliases, note_revision, marked)))
        },
    )?;
    let before = record;
    let (mut record, mut call, selected_aliases, note_revision, marked) = match claimed {
        Ok(claimed) => claimed,
        Err(ended) => return Ok(ended),
    };
    let claimed_revision = record_revision(&record);
    let mut last_owned_revision = claimed_revision.clone();
    let settlement_id = record.id.clone();
    let (op, inserted) = (record.op, record.google_task_id.is_empty());
    let settlement_path = record_path(work, &settlement_id);
    let settlement_alias = alias_for(&settlement_path)?;
    drop(workspace);
    // Never the fallback: a claim without gws ended above.
    let gws_bin = gws_bin.unwrap_or(Path::new("gws"));
    let output = run_gws(
        Command::new(gws_bin)
            .env("PATH", augmented_path())
            .args(gws_args(&call))
            .no_window(),
    );
    #[cfg(test)]
    PathTransactionLease::test_stage(
        &[work.to_path_buf()],
        "provider-return:task_integrations_drain",
    );
    let provider_succeeded = output.as_ref().is_ok_and(|result| result.status.success());
    let provider_id = if record.google_task_id.is_empty() {
        output
            .as_ref()
            .ok()
            .filter(|result| result.status.success())
            .and_then(|result| task_id_from_stdout(&result.stdout))
    } else {
        Some(record.google_task_id.clone())
    };
    // Without an ID, nobody knows whether an insert made an item.
    if provider_succeeded && provider_id.is_some() {
        run.sent.add(op, inserted);
    }
    let unknown_insert = op.creates_remote()
        && inserted
        && matches!(insert_outcome(&output), InsertOutcome::Unknown(_));
    // Kept for the case that it cannot be stored.
    let refusal = match &output {
        Ok(output) if !output.status.success() => Some(send_gate::output_detail(output)),
        Err(error) if error.started => Some(error.text.clone()),
        _ => None,
    };
    let commit = || {
        let workspace = AtaskWorkspaceLock::acquire(work)?;
        let mut request = transaction_request_with(work, Some(&call.task_path))?;
        for snapshot in &originals {
            request = request.require_parent_snapshot(snapshot)?;
        }
        with_path_transactions(request, |lease| {
            lease.before_effect()?;
            assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Modify)?;
            for (path, alias) in &selected_aliases {
                if alias_for(path)? != *alias {
                    return Err("Outbox selected alias changed; local commit rejected".into());
                }
                lease.ensure_covered([path.clone()])?;
            }
            let current = read_record(work, &record.id)?;
            if current.status != OutboxStatus::Syncing
                || record_revision(&current) != claimed_revision
            {
                return Err(
                    "outbox_record_changed: provider completed; local commit rejected".into(),
                );
            }
            let sent_note =
                crate::vault::resolve_inside_vault(&work.to_string_lossy(), &call.task_path)?;
            lease.ensure_covered([sent_note.clone()])?;
            let insert = (record.op.creates_remote() && record.google_task_id.is_empty())
                .then(|| insert_outcome(&output));
            let refused = matches!(insert, Some(InsertOutcome::NotCreated(_)));
            // Only a new ID or a finished change writes into the note, so only
            // that one can contradict a note that changed. A note that moved is
            // found by its line or its ID.
            let writes_note = match insert {
                Some(ref insert) => matches!(insert, InsertOutcome::Created(_)),
                None => provider_succeeded,
            };
            if writes_note
                && send_gate::note_stayed(work, &call)
                && write_back_revision(&sent_note, &call)? != note_revision
            {
                let conflict = crate::atask_lock::conflict("Task changed while the provider was running. Review the provider outcome before retrying");
                return Err(if call.op.is_calendar() {
                    crate::calendar_sync::name_note(conflict, &call.task_path)
                } else {
                    conflict
                });
            }
            let back_off = |record: &mut OutboxRecord, error: String| -> Result<(), String> {
                record.attempts = record.attempts.saturating_add(1);
                let retry_at = now + Duration::minutes(backoff_minutes(record.attempts));
                record.next_retry_at = Some(retry_at.to_rfc3339_opts(SecondsFormat::Secs, true));
                // The control follows from the new text, not from the mark of the call.
                record.last_error = Some(error.clone());
                record.last_error = Some(name_control(record, error));
                set_record_status_in_transaction(
                    lease,
                    work,
                    record,
                    OutboxStatus::RetryNeeded,
                    now_iso,
                )
            };
            let next = match output {
                Ok(output) if output.status.success() => {
                    // The attempt counter is NOT reset here: an upsert whose local
                    // follow-up work fails still has to back off on the documented
                    // schedule, or a persistently unwritable note would drive a remote
                    // patch every minute forever. It is cleared only once the record
                    // is genuinely done, below.
                    if record.op.creates_remote() {
                        if record.google_task_id.is_empty() {
                            let Some(created) = task_id_from_stdout(&output.stdout) else {
                                record.last_error = Some(send_gate::unknown_insert_text(
                                    &record,
                                    &format!(
                                        "upsert_response_missing_id: {}",
                                        send_gate::output_detail(&output)
                                    ),
                                ));
                                set_record_status_in_transaction(
                                    lease,
                                    work,
                                    &mut record,
                                    OutboxStatus::AuthBlocked,
                                    now_iso,
                                )?;
                                return Ok(OutboxStatus::AuthBlocked);
                            };
                            // Persist the id BEFORE marking synced: a crash here leaves
                            // a record whose retry patches rather than inserting again.
                            record.google_task_id = created;
                            record.link_pending = Some(true);
                            write_record_in_transaction(lease, work, &record)?;
                            last_owned_revision = record_revision(&record);
                        }
                        // The note is where later completes and reopens look up the
                        // task, so the record is not done until the ids land there.
                        // Staying recoverable is what stops a note that never received
                        // its googleTaskId from being upserted again later as a new
                        // task; the retry patches, so it cannot duplicate.
                        call.google_task_id = record.google_task_id.clone();
                        call.link_pending = record.link_pending;
                        if let Err(err) =
                            write_back_provider_ids(&workspace, lease, work, &mut call)
                        {
                            back_off(&mut record, format!("write_back_failed: {err}"))?;
                            return Ok(OutboxStatus::RetryNeeded);
                        }
                        // Stored before the ledger, or a failure there would write
                        // an ID again that a person has removed since.
                        if record.link_pending == Some(true) {
                            record.link_pending = Some(false);
                            write_record_in_transaction(lease, work, &record)?;
                            last_owned_revision = record_revision(&record);
                        }
                        if let Err(err) = crate::calendar_sync::remember_event(work, &call) {
                            back_off(&mut record, format!("write_back_failed: {err}"))?;
                            return Ok(OutboxStatus::RetryNeeded);
                        }
                    }
                    if record.op == OutboxOp::CalendarDelete {
                        if let Err(err) =
                            send_gate::settle_deleted_event(&workspace, lease, work, &call)
                        {
                            back_off(&mut record, format!("write_back_failed: {err}"))?;
                            return Ok(OutboxStatus::RetryNeeded);
                        }
                    }
                    record.attempts = 0;
                    record.next_retry_at = None;
                    record.last_error = None;
                    OutboxStatus::Synced
                }
                Ok(output) => {
                    let detail = send_gate::output_detail(&output);
                    if matches!(insert, Some(InsertOutcome::Unknown(_))) {
                        record.last_error = Some(send_gate::unknown_insert_text(&record, &detail));
                        OutboxStatus::AuthBlocked
                    } else if needs_sign_in(&detail) {
                        let detail = send_gate::with_next_step(&call, detail);
                        record.last_error = Some(detail);
                        OutboxStatus::AuthBlocked
                    } else if send_gate::item_gone(&detail) && !updates_item(&record) {
                        // Remote task/list is gone: the op is moot. Discharge the
                        // record (delete + event) instead of retrying forever. It
                        // counts as drained, but a new item was asked for and does
                        // not exist, so that one counts as failed.
                        if refused {
                            if let Err(err) =
                                send_gate::unmark_refused(&workspace, lease, work, &call)
                            {
                                back_off(&mut record, format!("{detail}\n{err}"))?;
                                return Ok(OutboxStatus::RetryNeeded);
                            }
                        }
                        if record.op == OutboxOp::CalendarDelete {
                            if let Err(err) =
                                send_gate::settle_deleted_event(&workspace, lease, work, &call)
                            {
                                back_off(&mut record, format!("write_back_failed: {err}"))?;
                                return Ok(OutboxStatus::RetryNeeded);
                            }
                        }
                        fs::remove_file(record_path(work, &record.id))
                            .map_err(|err| format!("Cannot drop terminal outbox record: {err}"))?;
                        let _ = crate::today_store::append_task_event_for(
                            work,
                            now_iso.get(..10).unwrap_or(now_iso),
                            "outbox_dropped_terminal",
                            None,
                            json!({ "id": record.id, "op": record.op, "error": detail }),
                            now_iso.to_string(),
                        );
                        if refused {
                            run.ended.push(record.id.clone());
                            run.refused.push(RefusedInsert {
                                rel_path: call.task_path.clone(),
                                reason: detail,
                            });
                            return Ok(OutboxStatus::RetryNeeded);
                        }
                        return Ok(OutboxStatus::Synced);
                    } else {
                        let detail = send_gate::with_next_step(&call, detail);
                        back_off(&mut record, detail)?;
                        return Ok(OutboxStatus::RetryNeeded);
                    }
                }
                Err(err) if !err.started => {
                    // No request was made, so the row and its note are again what
                    // they were. The run then goes on as one without gws.
                    if err.too_large {
                        // Only this one cannot be sent, so the others go on. The line stays:
                        // it leads to the note when its title is another one.
                        record = OutboxRecord {
                            link_pending: record.link_pending,
                            ..before.clone()
                        };
                        let error = format!(
                            "request_too_large: this request for {} is too large for gws, so nothing was sent. Shorten the title of the note; the next sync then tries again",
                            call.task_path
                        );
                        // No call was made, so this is no attempt and sets no new time.
                        record.last_error = Some(error.clone());
                        record.last_error = Some(name_control(&record, error));
                        let status = OutboxStatus::RetryNeeded;
                        store_held(lease, work, &mut record, status, now_iso)?;
                        return Ok(status);
                    }
                    let mut error = gws_not_started(gws_bin, &err.text);
                    if let Some((before, now)) = &marked {
                        // A note that changed since then loses only the line. A line
                        // that stays names a request that still waits for this note.
                        let restored = send_gate::replace_note(
                            &workspace,
                            lease,
                            work,
                            call.op,
                            &call.task_path,
                            now,
                            before,
                        )
                        .or_else(|_| send_gate::unmark_refused(&workspace, lease, work, &call));
                        if let Err(line) = restored {
                            error = format!("{error}\n{}", name_control(&call, line));
                        }
                    }
                    run.error = Some(error);
                    write_record_in_transaction(lease, work, before)?;
                    return Ok(OutboxStatus::Ready);
                }
                Err(err) if matches!(insert, Some(InsertOutcome::Unknown(_))) => {
                    record.last_error = Some(send_gate::unknown_insert_text(&record, &err.text));
                    OutboxStatus::AuthBlocked
                }
                Err(err) => {
                    back_off(&mut record, err.text)?;
                    return Ok(OutboxStatus::RetryNeeded);
                }
            };
            set_record_status_in_transaction(lease, work, &mut record, next, now_iso)?;
            Ok(next)
        })
    };
    let ended = match commit() {
        Ok(status) => {
            // `Ready` is a row that was put back as it was: nothing of it is saved.
            let saved = (status != OutboxStatus::Ready).then_some(record);
            Ok((status, saved))
        }
        Err(error) if provider_succeeded => {
            let detail = format!("{PROVIDER_LOCAL_COMMIT_FAILED} {error}");
            // The task/events selection may be stale, while the original outbox
            // still safely accepts a provider receipt. This fresh narrow lease
            // never recreates a vanished root and never overwrites a changed row.
            let settle = || -> Result<(), String> {
                let _workspace = AtaskWorkspaceLock::acquire(work)?;
                let request =
                    PathTransactionRequest::new([outbox_dir_for(work), settlement_path.clone()])?
                        .require_parent_snapshot(&parent)?
                        .require_parent_snapshot(&outbox_parent)?
                        .with_workspace_registry()?;
                with_path_transactions(request, |lease| {
                    lease.before_effect()?;
                    assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Modify)?;
                    if alias_for(&settlement_path)? != settlement_alias {
                        return Err("Outbox receipt alias changed".into());
                    }
                    let mut stored = read_record(work, &settlement_id)?;
                    if stored.status != OutboxStatus::Syncing
                        || record_revision(&stored) != last_owned_revision
                    {
                        return Err("Outbox receipt revision changed".into());
                    }
                    if let Some(id) = &provider_id {
                        if stored.op.creates_remote() && stored.google_task_id.is_empty() {
                            stored.link_pending = Some(true);
                        }
                        stored.google_task_id = id.clone();
                    }
                    stored.last_error = Some(
                        if stored.op.creates_remote() && stored.google_task_id.is_empty() {
                            send_gate::unknown_insert_text(&stored, &detail)
                        } else {
                            detail.clone()
                        },
                    );
                    set_record_status_in_transaction(
                        lease,
                        work,
                        &mut stored,
                        OutboxStatus::AuthBlocked,
                        now_iso,
                    )
                })
            };
            match settle() {
                Ok(()) => Err(detail),
                Err(settlement_error) => Err(format!(
                    "{detail}; settlement_record_failed: {settlement_error}"
                )),
            }
        }
        Err(error) => Err(error),
    };
    ended.map_err(|mut error| {
        if let Some(refusal) = refusal {
            run.sign_in_not_stored =
                !unknown_insert && needs_sign_in(&refusal);
            error = format!("{}\n{error}", send_gate::with_next_step(&call, refusal));
        }
        if outbox_parent.revalidate().is_err() {
            let look = if provider_succeeded || unknown_insert {
                format!(
                    ", and look for this item in {} before you send the request again",
                    send_gate::target(op).0
                )
            } else {
                String::new()
            };
            error = format!(
                "{error}\nThe folder {} was moved or replaced while Maru was sending. Put the original folder back{look}",
                outbox_dir_for(work).display()
            );
        }
        // Google may have the item, also when Maru cannot store that.
        if unknown_insert {
            send_gate::unknown_insert_text(&call, &error)
        } else {
            error
        }
    })
}

/// Drain due outbox records (`ready`, or `retryNeeded` past `nextRetryAt`)
/// through `gws`. Idempotent: records that are not due are untouched, and a
/// second drain with no changes is a no-op. `authBlocked` records are
/// skipped until `task_integrations_retry` requeues them.
pub fn task_integrations_drain(
    work_path: String,
    now_iso: String,
    gws_path: Option<String>,
) -> Result<DrainOutcome, String> {
    drain_counting(work_path, now_iso, gws_path, None, |_| true)
}

/// Send every due record of the wanted kinds. A record of another kind stays as
/// it is and is not a part of the outcome.
///
/// `ids` limits the run to the rows a person chose: those are sent before their
/// next try and while blocked, and no other row is touched. A chosen row that
/// cannot be sent keeps its record, with the reason in `unfinished`.
///
/// An error that stops the run is returned as text with the rows before it.
pub(crate) fn drain_counting(
    work_path: String,
    now_iso: String,
    gws_path: Option<String>,
    ids: Option<&[String]>,
    wanted: impl Fn(OutboxOp) -> bool,
) -> Result<DrainOutcome, String> {
    let mut outcome = drain_reporting(work_path, now_iso, gws_path, ids, wanted)?;
    match outcome.error.take() {
        Some(error) => Err(outcome.named_in(error)),
        None => Ok(outcome),
    }
}

const OTHER_SYNC: &str = "Another sync is sending this request or has just changed it, so it was not sent here. Open Today again to check its state";

/// The same run, but an error that stops it is part of the outcome and every
/// row it leaves behind has its entry. `Err` means that nothing was sent; the
/// panel then shows every request it asked for as not sent. Both also tell when
/// an interrupted row could not be checked, after the error of the run itself.
pub(crate) fn drain_reporting(
    work_path: String,
    now_iso: String,
    gws_path: Option<String>,
    ids: Option<&[String]>,
    wanted: impl Fn(OutboxOp) -> bool,
) -> Result<DrainOutcome, String> {
    let mut unchecked = None;
    match drain_rows(work_path, now_iso, gws_path, ids, wanted, &mut unchecked) {
        Ok(mut outcome) => {
            outcome.error = match outcome.error {
                Some(error) => Some(with_unchecked(error, unchecked)),
                None => unchecked,
            };
            Ok(outcome)
        }
        Err(error) => Err(with_unchecked(error, unchecked)),
    }
}

fn drain_rows(
    work_path: String,
    now_iso: String,
    gws_path: Option<String>,
    ids: Option<&[String]>,
    wanted: impl Fn(OutboxOp) -> bool,
    unchecked: &mut Option<String>,
) -> Result<DrainOutcome, String> {
    let work = normalize_existing_dir(&work_path)?;
    let now = parse_now(&now_iso)?;
    let mut outcome = DrainOutcome {
        chosen: ids.is_some(),
        ..DrainOutcome::default()
    };
    // Legacy interrupted records recover as ready; marked provider calls require
    // manual settlement and cannot be automatically replayed. The recovery may
    // have written some of the rows when it fails, so it writes the time of this
    // run, and its error is a part of the outcome.
    let workspace = AtaskWorkspaceLock::acquire(&work)?;
    let caller_parent = PathTransactionParent::capture(Path::new(&work_path))?;
    let recovery = with_path_transactions(
        outbox_transaction_request(&work)?.require_parent_snapshot(&caller_parent)?,
        |lease| {
            admit_recovery(&workspace, lease, &work)?;
            let (recovery, left) = recover_admitted(lease, &work, ids, &now_iso);
            *unchecked = left;
            Ok(recovery)
        },
    )?;
    let mut due = Vec::new();
    let OutboxListing {
        records,
        unreadable,
        ..
    } = list_all_records(&work)?;
    outcome.read.clone_from(&records);
    for id in ids.unwrap_or_default() {
        let path = record_path(&work, id);
        if let Some(entry) = unreadable
            .iter()
            .find(|entry| Path::new(&entry.file) == path)
        {
            outcome.unfinished.push(UnfinishedRequest {
                id: id.clone(),
                rel_path: entry.file.clone(),
                state: UnfinishedState::NotSent,
                reason: format!(
                    "This request file cannot be read, so it was not sent: {}. Repair the file or its permissions, then open Today again",
                    entry.reason
                ),
                sign_in_required: false,
                other_sync: false,
                updated_at: None,
                attempts: 0,
            });
        }
    }
    if let Err(error) = recovery {
        for record in records
            .iter()
            .filter(|r| is_chosen(ids, r) && wanted(r.op) && r.status != OutboxStatus::Synced)
        {
            // Google may have this one, which no answer may hide. A row that
            // is still being sent has the same text only for a crash.
            let unknown = record.status != OutboxStatus::Syncing && send_gate::needs_check(record);
            let reason = if unknown {
                send_gate::held_reason(record)
            } else {
                format!(
                    "The run stopped before it sent anything: {error}. Settle that, then send this request again"
                )
            };
            outcome.leave(record, UnfinishedState::NotSent, reason);
        }
        outcome.error = Some(error);
        return Ok(outcome);
    }
    // A row that only its note ends needs no gws, so it cannot wait for one.
    let mut gws_bin = resolve_gws(gws_path.as_deref());
    let newer = std::cell::OnceCell::new();
    let mut guard = InsertGuard::new(&work, &records);
    for record in records
        .iter()
        .filter(|record| is_chosen(ids, record) && wanted(record.op))
        .cloned()
    {
        let chosen = outcome.chosen;
        // The recovery above leaves a row `syncing` only when another sync may
        // still have it, so not even its note may end it here.
        if record.status == OutboxStatus::Syncing
            || !(record_due(&record, now)
                || guard.released(&record)
                || guard.reason_changed(&record)
                || chosen && (can_be_chosen(&record) || guard.needs_no_call(&record)))
        {
            // Only a row to check in Google stays behind when it was chosen, or
            // one that another sync has.
            if chosen
                && matches!(
                    record.status,
                    OutboxStatus::RetryNeeded | OutboxStatus::AuthBlocked
                )
            {
                outcome.blocked += 1;
                if send_gate::insert_unconfirmed(&record) {
                    outcome.unconfirmed += 1;
                }
                let reason = name_control(&record, guard.held_now(&record));
                outcome.leave(&record, UnfinishedState::Held, reason);
            } else if chosen && record.status != OutboxStatus::Synced {
                let reason = unchecked
                    .clone()
                    .filter(|_| record.status == OutboxStatus::Syncing)
                    .unwrap_or_else(|| OTHER_SYNC.into());
                outcome.leave(&record, UnfinishedState::NotSent, reason);
            }
            continue;
        }
        // A local Ready row is evidence for recovery until acknowledgement.
        // Leave its exact bytes alone and never call a provider while held.
        let cause = match crate::web_actions::receipt_intent::pending(&work, &record) {
            Ok(false) => {
                // One reading of the notes tells for every row what needs gws.
                match (&gws_bin, guard.decide(&record)) {
                    (Err(error), Decision::Send(..)) => {
                        outcome.leave(&record, UnfinishedState::NotSent, error.clone());
                        outcome.error = Some(error.clone());
                    }
                    (_, decision) => {
                        let answered =
                            matches!(decision, Decision::Settle | Decision::WriteBack);
                        due.push((answered, record));
                    }
                }
                continue;
            }
            Ok(true) => "missing or inconsistent acknowledgement, or unfinished intent. Review the pending web action and apply it again.".to_string(),
            Err(reason) => reason,
        };
        outcome.blocked += 1;
        let id = record.web_action_id.as_deref().unwrap_or_default();
        let reason = format!("Receipt {id}: {cause}");
        outcome.leave(&record, UnfinishedState::Held, reason);
    }
    drop(workspace);
    // The rows that a note ends come first, so no other row can stop them.
    due.sort_by_key(|(answered, _)| !answered);
    let mut stopped: Option<(String, String)> = None;
    let mut wrote_notes = false;
    for (answered, record) in due {
        if let Some((path, error)) = stopped.as_ref().filter(|_| !answered) {
            let reason = format!(
                "The run stopped at {path} before this request, so it was not sent: {error}. Settle that one, then choose Retry here"
            );
            outcome.leave(&record, UnfinishedState::NotSent, reason);
            continue;
        }
        let gws = gws_bin.as_deref().ok();
        let mut drained = Ok(None);
        if gws.is_none() && !answered {
            if wrote_notes && newer.get().is_none() {
                // The rows before this one may have changed notes.
                let records = newer.get_or_init(|| list_records(&work).unwrap_or_default());
                guard = InsertGuard::new(&work, records);
            }
            drained = hold_record(
                &guard,
                &work,
                &record,
                &now_iso,
                now,
                &caller_parent,
                &mut outcome,
            );
        }
        let drained = drained.and_then(|held| match held {
            Some(held) => Ok(held),
            None => {
                wrote_notes = true;
                drain_record(
                    &work,
                    gws,
                    &record,
                    &now_iso,
                    now,
                    &caller_parent,
                    &mut outcome,
                )
            }
        });
        let (status, saved) = match drained {
            Ok(drained) => drained,
            Err(error) => {
                // Google has the change or may have it, so the person must look
                // before a retry.
                let unknown = error.starts_with(PROVIDER_OUTCOME_UNKNOWN);
                let sign_in = std::mem::take(&mut outcome.sign_in_not_stored);
                if unknown || error.starts_with(PROVIDER_LOCAL_COMMIT_FAILED) {
                    outcome.blocked += 1;
                    outcome.unconfirmed += usize::from(unknown);
                    outcome.leave(&record, UnfinishedState::Held, error.clone());
                } else if sign_in {
                    outcome.blocked += 1;
                    outcome.sign_in_required = true;
                    outcome.unfinished.push(UnfinishedRequest {
                        id: record.id.clone(),
                        rel_path: record.task_path.clone(),
                        // As for an answer that was stored.
                        state: if outcome.chosen {
                            UnfinishedState::Failed
                        } else {
                            UnfinishedState::Held
                        },
                        reason: error.clone(),
                        sign_in_required: true,
                        other_sync: false,
                        updated_at: Some(record.updated_at.clone()),
                        attempts: record.attempts,
                    });
                } else {
                    outcome.failed += 1;
                    outcome.leave(&record, UnfinishedState::Failed, error.clone());
                }
                if stopped.is_none() {
                    outcome.error = Some(error.clone());
                    stopped = Some((record.task_path, error));
                }
                continue;
            }
        };
        #[cfg(test)]
        PathTransactionLease::test_stage(
            std::slice::from_ref(&work),
            "recorded:task_integrations_drain",
        );
        // Only an untouched record has nothing saved and is still ready.
        if status == OutboxStatus::Ready && saved.is_none() {
            if gws_bin.is_ok() {
                // This gws cannot be started.
                gws_bin = Err(outcome.error.clone().unwrap_or_default());
            }
            let error = gws_bin.clone().err().unwrap_or_default();
            outcome.leave(&record, UnfinishedState::NotSent, error.clone());
            outcome.error = Some(error);
            continue;
        }
        // The record of a refused insert is gone and was never saved with this
        // status; `refused` has its reason.
        let stored = match status {
            OutboxStatus::Synced | OutboxStatus::Syncing => None,
            _ => saved.filter(|saved| saved.status == status),
        }
        .map(|mut saved| {
            fill_wire_fields(&mut saved);
            saved
        });
        if let Some(stored) = &stored {
            let sign_in_required = stored.sign_in_required == Some(true);
            outcome.sign_in_required |= sign_in_required;
            outcome.unfinished.push(UnfinishedRequest {
                id: stored.id.clone(),
                rel_path: stored.task_path.clone(),
                // A chosen row that Maru holds is not saved, so this is Google's.
                state: if status == OutboxStatus::AuthBlocked && !outcome.chosen {
                    UnfinishedState::Held
                } else {
                    UnfinishedState::Failed
                },
                reason: stored.last_error.clone().unwrap_or_default(),
                sign_in_required,
                other_sync: false,
                updated_at: Some(stored.updated_at.clone()),
                attempts: stored.attempts,
            });
        }
        match status {
            OutboxStatus::Synced => {
                outcome.drained += 1;
                outcome.ended.push(record.id);
            }
            OutboxStatus::AuthBlocked => {
                outcome.blocked += 1;
                // A held chosen row was not saved and is still what it was.
                if send_gate::insert_unconfirmed(stored.as_ref().unwrap_or(&record)) {
                    outcome.unconfirmed += 1;
                }
            }
            // Another drain owns this record.
            OutboxStatus::Syncing => {
                if outcome.chosen {
                    outcome.leave(&record, UnfinishedState::NotSent, OTHER_SYNC.into());
                }
            }
            _ => outcome.failed += 1,
        }
    }
    Ok(outcome)
}

/// Requeue `retryNeeded`/`authBlocked` records (all, or only `ids`) so the
/// next drain attempts them again immediately.
pub fn task_integrations_retry(
    work_path: String,
    ids: Option<Vec<String>>,
    now_iso: String,
) -> Result<RetryOutcome, String> {
    let work = normalize_existing_dir(&work_path)?;
    parse_now(&now_iso)?;
    let _workspace = AtaskWorkspaceLock::acquire(&work)?;
    with_path_transactions(
        outbox_transaction_request(&work)?.require_parent(Path::new(&work_path))?,
        |lease| task_integrations_retry_in_transaction(lease, &work, ids, &now_iso),
    )
}

pub(crate) fn task_integrations_retry_in_transaction(
    lease: &PathTransactionLease,
    work: &Path,
    ids: Option<Vec<String>>,
    now_iso: &str,
) -> Result<RetryOutcome, String> {
    lease.ensure_covered([outbox_dir_for(work)])?;
    lease.ensure_workspace_registry()?;
    lease.before_effect()?;
    assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Modify)?;
    let records = list_records(work)?;
    let guard = InsertGuard::new(work, &records);
    if records.iter().any(|record| {
        matches!(
            record.status,
            OutboxStatus::RetryNeeded | OutboxStatus::AuthBlocked
        ) && ids.as_ref().is_none_or(|ids| ids.contains(&record.id))
            && send_gate::insert_unconfirmed(record)
            && !guard.released(record)
    }) {
        return Err("provider_outcome_requires_reconciliation: external result is unknown and no safe provider task ID is available".into());
    }
    let mut requeued = 0;
    for mut record in records {
        if !matches!(
            record.status,
            OutboxStatus::RetryNeeded | OutboxStatus::AuthBlocked
        ) {
            continue;
        }
        if let Some(ids) = &ids {
            if !ids.iter().any(|id| id == &record.id) {
                continue;
            }
        }
        record.next_retry_at = None;
        if record.op.creates_remote()
            && record.google_task_id.is_empty()
            && !send_gate::insert_unconfirmed(&record)
        {
            // It was not made. A `Ready` row of an older version does not show that.
            record.link_pending = Some(false);
        }
        set_record_status_in_transaction(lease, work, &mut record, OutboxStatus::Ready, now_iso)?;
        requeued += 1;
    }
    Ok(RetryOutcome { requeued })
}

/// All outbox records, for the frontend sync-status surface. Opening Today leaves
/// a `syncing` row that it cannot check, so the list tells why, as the recovery
/// found it: this takes no lock and creates no file. An insert that an
/// older version stored gets the next step of this one; its file stays as it is.
pub fn read_task_integrations(work_path: String) -> Result<OutboxListing, String> {
    let work = normalize_existing_dir(&work_path)?;
    let mut listing = list_all_records(&work)?;
    for record in &mut listing.records {
        if !matches!(record.status, OutboxStatus::Syncing | OutboxStatus::Synced)
            && send_gate::insert_unconfirmed(record)
        {
            record.last_error = Some(send_gate::shown_reason(record));
        }
    }
    listing.unchecked = send_lock::left_unchecked(&work, &listing.records);
    Ok(listing)
}

#[cfg(test)]
pub(crate) fn stored_requests(work_path: String) -> Result<Vec<OutboxRecord>, String> {
    Ok(list_all_records(&normalize_existing_dir(&work_path)?)?.records)
}

/// IPC owns its arguments; filesystem walks, admission waits and gws all run
/// on blocking workers. The original synchronous entries serve Rust callers.
pub mod ipc {
    use super::*;
    #[tauri::command]
    pub async fn task_integrations_drain(
        work_path: String,
        now_iso: String,
        gws_path: Option<String>,
        ids: Option<Vec<String>>,
    ) -> Result<DrainOutcome, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:task_integrations_drain",
            );
            drain_reporting(work_path, now_iso, gws_path, ids.as_deref(), |_| true)
        })
        .await
        .map_err(|err| format!("task_integrations_drain_task_failed: {err}"))?
    }
    #[tauri::command]
    pub async fn task_integrations_retry(
        work_path: String,
        ids: Option<Vec<String>>,
        now_iso: String,
    ) -> Result<RetryOutcome, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:task_integrations_retry",
            );
            super::task_integrations_retry(work_path, ids, now_iso)
        })
        .await
        .map_err(|err| format!("task_integrations_retry_task_failed: {err}"))?
    }
    #[tauri::command]
    pub async fn read_task_integrations(work_path: String) -> Result<OutboxListing, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:read_task_integrations",
            );
            super::read_task_integrations(work_path)
        })
        .await
        .map_err(|err| format!("read_task_integrations_task_failed: {err}"))?
    }
}

#[cfg(test)]
mod insert_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const NOW: &str = "2026-07-21T09:00:00+09:00";

    #[test]
    fn an_entry_that_cannot_be_listed_is_an_error() {
        use std::io::{Error, ErrorKind};
        let list = |kind| all_listed(vec![Ok(1), Err(Error::from(kind)), Ok(2)].into_iter());
        assert_eq!(
            list(ErrorKind::PermissionDenied).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(list(ErrorKind::NotFound).unwrap(), [1, 2]);
    }

    fn write_fake_gws(dir: &Path, name: &str, body: &str) -> PathBuf {
        let bin = dir.join(name);
        crate::test_support::write_executable_fixture(&bin, body, 0o755).unwrap();
        assert_eq!(resolve_gws(Some(bin.to_str().unwrap())).unwrap(), bin);
        bin
    }

    /// A record of `gtask-1`. An open one gets the note that asks for it.
    fn sample_record(work: &Path, op: OutboxOp, status: OutboxStatus) -> OutboxRecord {
        fs::create_dir_all(work.join(".maru")).unwrap();
        let note = work.join("tasks/active/task.md");
        if status != OutboxStatus::Prepared && op != OutboxOp::Delete && !note.exists() {
            let done = if op == OutboxOp::Complete {
                "done"
            } else {
                "active"
            };
            fs::create_dir_all(note.parent().unwrap()).unwrap();
            fs::write(
                &note,
                format!("---\nstatus: {done}\ngoogleTaskId: gtask-1\n---\n# Ship it\n"),
            )
            .unwrap();
        }
        enqueue_record(
            work,
            OutboxRecordDraft {
                op,
                task_path: "tasks/active/task.md".to_string(),
                google_task_id: "gtask-1".to_string(),
                google_task_list_id: None,
                payload: None,
                status,
                web_action_id: None,
                calendar_id: None,
                calendar: None,
            },
            NOW,
        )
        .unwrap()
    }

    #[test]
    fn backoff_schedule_is_1_5_15_60_then_hourly() {
        assert_eq!(backoff_minutes(1), 1);
        assert_eq!(backoff_minutes(2), 5);
        assert_eq!(backoff_minutes(3), 15);
        assert_eq!(backoff_minutes(4), 60);
        assert_eq!(backoff_minutes(5), 60);
        assert_eq!(backoff_minutes(12), 60);
    }

    #[test]
    fn gws_args_match_op_shapes() {
        let tmp = tempfile::tempdir().unwrap();
        let mut record = sample_record(tmp.path(), OutboxOp::Complete, OutboxStatus::Ready);
        let args = gws_args(&record);
        assert_eq!(
            args,
            vec![
                "tasks",
                "tasks",
                "patch",
                "--params",
                r#"{"task":"gtask-1","tasklist":"@default"}"#,
                "--json",
                r#"{"status":"completed"}"#,
                "--format",
                "json"
            ]
        );
        record.op = OutboxOp::Reopen;
        assert_eq!(
            gws_args(&record),
            vec![
                "tasks",
                "tasks",
                "patch",
                "--params",
                r#"{"task":"gtask-1","tasklist":"@default"}"#,
                "--json",
                r#"{"status":"needsAction"}"#,
                "--format",
                "json"
            ]
        );
        record.op = OutboxOp::Delete;
        let args = gws_args(&record);
        assert_eq!(args[2], "delete");
        assert!(!args.contains(&"--json".to_string()));
        record.google_task_list_id = Some("list-9".to_string());
        assert!(
            gws_args(&record).contains(&r#"{"task":"gtask-1","tasklist":"list-9"}"#.to_string())
        );
    }

    #[test]
    fn damaged_web_ledger_blocks_only_the_web_record() {
        let home = crate::atomic_file::phase08_06::Home::new();
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        let work = tmp.path();
        let mut web = sample_record(work, OutboxOp::Complete, OutboxStatus::Ready);
        let id = uuid::Uuid::new_v4().to_string();
        web.web_action_id = Some(id.clone());
        web.google_task_id = "web-only".into();
        write_record(work, &web).unwrap();
        fs::write(
            work.join("tasks/active/web.md"),
            "---\nstatus: done\ngoogleTaskId: web-only\n---\n# Web\n",
        )
        .unwrap();
        let original = fs::read(record_path(work, &web.id)).unwrap();
        let local = sample_record(work, OutboxOp::Complete, OutboxStatus::Ready);
        let ledger = today_dir(work).join("web-actions/applied.jsonl");
        fs::create_dir_all(ledger.parent().unwrap()).unwrap();
        let ack = json!({"id":id,"operation":"complete","taskPath":web.task_path,"appliedAt":NOW});
        fs::write(&ledger, format!("{ack}\n{{\"id\":\"broken\"}}\n")).unwrap();
        let log = work.join("called");
        let fake = write_fake_gws(
            work,
            "fake-gws",
            "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/called\"\n",
        );
        let drain = || {
            task_integrations_drain(
                work.to_string_lossy().into_owned(),
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
            )
            .unwrap()
        };
        let outcome = drain();
        assert_eq!(
            (outcome.drained, outcome.blocked, outcome.failed),
            (1, 1, 0)
        );
        assert_eq!(fs::read(record_path(work, &web.id)).unwrap(), original);
        assert_eq!(outcome.unfinished.len(), 1);
        assert!(outcome
            .reason_of(&web.id)
            .unwrap()
            .contains("Web action held"));
        assert_eq!(
            read_record(work, &local.id).unwrap().status,
            OutboxStatus::Synced
        );
        let calls = fs::read_to_string(&log).unwrap();
        assert_eq!(calls.lines().count(), 1);
        assert!(calls.contains("gtask-1") && !calls.contains("web-only"));
        fs::write(ledger, format!("{ack}\n")).unwrap();
        let resumed = drain();
        assert_eq!((resumed.drained, resumed.blocked), (1, 0));
        assert!(resumed.unfinished.is_empty());
        assert_eq!(fs::read_to_string(log).unwrap().lines().count(), 2);
    }

    #[test]
    fn drain_marks_success_synced_and_second_drain_is_noop() {
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let work = tmp.path();
        let log = tmp.path().join("gws-args.log");
        let fake = write_fake_gws(
            tmp.path(),
            "gws-ok",
            &format!("#!/bin/sh\necho \"$@\" >> {}\nexit 0\n", log.display()),
        );
        sample_record(work, OutboxOp::Complete, OutboxStatus::Ready);

        let outcome = task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(outcome.drained, 1);
        assert_eq!(outcome.failed, 0);
        let records = stored_requests(work_path.clone()).unwrap();
        assert_eq!(records[0].status, OutboxStatus::Synced);
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("tasks tasks patch"));
        assert!(logged.contains(r#"{"status":"completed"}"#));

        // Idempotent: nothing due anymore.
        let second = task_integrations_drain(
            work_path,
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(second.drained, 0);
        assert_eq!(second.failed, 0);
        assert_eq!(second.blocked, 0);
    }

    #[test]
    fn drain_auth_failure_blocks_until_retry_requeues() {
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let work = tmp.path();
        let fake = write_fake_gws(
            tmp.path(),
            "gws-auth",
            "#!/bin/sh\necho 'token expired: re-login required' >&2\nexit 1\n",
        );
        sample_record(work, OutboxOp::Complete, OutboxStatus::Ready);

        let outcome = task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(outcome.blocked, 1);
        assert_eq!(outcome.drained, 0);
        assert_eq!(
            stored_requests(work_path.clone()).unwrap()[0].status,
            OutboxStatus::AuthBlocked
        );

        // Drain skips authBlocked records.
        let skipped = task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(skipped.blocked, 0);
        assert_eq!(skipped.drained, 0);

        // Retry requeues so the next drain attempts again.
        let retry = task_integrations_retry(work_path.clone(), None, NOW.to_string()).unwrap();
        assert_eq!(retry.requeued, 1);
        let record = &stored_requests(work_path.clone()).unwrap()[0];
        assert_eq!(record.status, OutboxStatus::Ready);
        assert!(record.next_retry_at.is_none());

        let again = task_integrations_drain(
            work_path,
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(again.blocked, 1);
    }

    /// A failing gws 0.22.5 call: the keyring banner and the error label go to
    /// stderr, the pretty-printed JSON error goes to stdout.
    fn gws_failure(code: u16, message: &str) -> [String; 2] {
        [
            format!("Using keyring backend: keyring\nerror[api]: {message}"),
            format!(
                "{{\n  \"error\": {{\n    \"code\": {code},\n    \"message\": \"{message}\",\n    \"reason\": \"synthetic\"\n  }}\n}}"
            ),
        ]
    }

    pub(crate) fn gws_failure_script(code: u16, message: &str) -> String {
        let [stderr, stdout] = gws_failure(code, message);
        format!(
            "#!/bin/sh\ncat >&2 <<'STDERR'\n{stderr}\nSTDERR\ncat <<'STDOUT'\n{stdout}\nSTDOUT\nexit 1\n"
        )
    }

    /// What a record keeps of that failure.
    pub(crate) fn gws_failure_text(code: u16, message: &str) -> String {
        gws_failure(code, message).join("\n")
    }

    /// What happens to a request that is no insert, by the answer of Google.
    #[test]
    fn the_code_of_google_decides_whether_a_request_waits_ends_or_is_held() {
        // A run reads the workspace registry, which other tests move under this lock.
        let _home = crate::skill_host::fs::test_maru_home_lock();
        let retry = Some((OutboxStatus::RetryNeeded, None));
        let held = Some((OutboxStatus::AuthBlocked, Some(true)));
        for (code, message, left) in [
            (400, "synthetic", retry),
            (403, "Rate limit exceeded", retry),
            (404, "synthetic", None),
            (408, "synthetic", retry),
            (410, "synthetic", None),
            (429, "synthetic", retry),
            (500, "synthetic", retry),
            (401, "synthetic", held),
            (403, "Insufficient authentication scopes", held),
        ] {
            for banner in [true, false] {
                let case = format!("{code} {message}, banner {banner}");
                let tmp = tempfile::tempdir().unwrap();
                let work = tmp.path();
                let work_path = work.to_string_lossy().to_string();
                let calls = work.join("calls.log");
                let mut script = gws_failure_script(code, message).replacen(
                    "#!/bin/sh\n",
                    &format!("#!/bin/sh\necho call >> '{}'\n", calls.display()),
                    1,
                );
                if !banner {
                    script = script.replace("Using keyring backend: keyring\n", "");
                }
                let fake = write_fake_gws(work, "gws-failure", &script);
                let sample = sample_record(work, OutboxOp::Complete, OutboxStatus::Ready);
                let drain = || {
                    task_integrations_drain(
                        work_path.clone(),
                        NOW.to_string(),
                        Some(fake.to_string_lossy().to_string()),
                    )
                    .unwrap()
                };

                let first = drain();
                let is = |status| usize::from(left.is_some_and(|(left, _)| left == status));
                assert_eq!(
                    (first.blocked, first.failed, first.drained),
                    (
                        is(OutboxStatus::AuthBlocked),
                        is(OutboxStatus::RetryNeeded),
                        usize::from(left.is_none())
                    ),
                    "{case}"
                );
                assert_eq!(first.sign_in_required, left == held, "{case}");
                let shown = stored_requests(work_path.clone()).unwrap();
                let Some((status, sign_in)) = left else {
                    assert!(shown.is_empty(), "{case}");
                    continue;
                };
                assert_eq!(shown[0].status, status, "{case}");
                assert_eq!(shown[0].sign_in_required, sign_in, "{case}");
                assert_eq!(shown[0].next_retry_at.is_some(), left == retry, "{case}");
                let path = record_path(work, &sample.id);
                let stored = fs::read_to_string(&path).unwrap();
                assert!(!stored.contains("signInRequired"), "{stored}");

                // Held or not yet due: a second drain sends nothing.
                let second = drain();
                assert_eq!((second.blocked, second.sign_in_required), (0, false));
                assert_eq!(fs::read_to_string(&calls).unwrap().lines().count(), 1);
                assert_eq!(fs::read_to_string(&path).unwrap(), stored);
            }
        }
    }

    #[test]
    fn reconciliation_errors_never_ask_for_a_sign_in() {
        for prefix in [PROVIDER_OUTCOME_UNKNOWN, PROVIDER_LOCAL_COMMIT_FAILED] {
            assert!(!needs_sign_in(&format!(
                "{prefix} cannot write tasks/active/author.md"
            )));
        }
    }

    #[test]
    fn drain_non_auth_failure_retries_with_backoff() {
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let work = tmp.path();
        let fake = write_fake_gws(
            tmp.path(),
            "gws-down",
            "#!/bin/sh\necho 'network unreachable' >&2\nexit 1\n",
        );
        sample_record(work, OutboxOp::Delete, OutboxStatus::Ready);

        let outcome = task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(outcome.failed, 1);
        let record = &stored_requests(work_path.clone()).unwrap()[0];
        assert_eq!(record.status, OutboxStatus::RetryNeeded);
        assert_eq!(record.attempts, 1);
        // First backoff step: 1 minute after now.
        assert_eq!(
            record.next_retry_at.as_deref(),
            Some("2026-07-21T09:01:00+09:00")
        );

        // Not yet due: drain one second later skips it.
        let early = task_integrations_drain(
            work_path.clone(),
            "2026-07-21T09:00:30+09:00".to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(early.failed, 0);

        // Due again after the backoff elapses: second failure backs off 5m.
        let later = task_integrations_drain(
            work_path.clone(),
            "2026-07-21T09:01:00+09:00".to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(later.failed, 1);
        let record = &stored_requests(work_path).unwrap()[0];
        assert_eq!(record.attempts, 2);
        assert_eq!(
            record.next_retry_at.as_deref(),
            Some("2026-07-21T09:06:00+09:00")
        );
    }

    #[test]
    fn drain_terminal_failure_drops_record_instead_of_retrying() {
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let fake = write_fake_gws(
            tmp.path(),
            "gws-404",
            &gws_failure_script(404, "Task not found"),
        );
        sample_record(tmp.path(), OutboxOp::Complete, OutboxStatus::Ready);

        let outcome = task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        // Remote task is gone: the op is moot — discharged, not retried.
        assert_eq!(outcome.drained, 1);
        assert_eq!(outcome.failed, 0);
        assert!(list_records(tmp.path()).unwrap().is_empty());
        let events =
            fs::read_to_string(tmp.path().join(".maru/today/events/2026-07.jsonl")).unwrap();
        assert!(events.contains("outbox_dropped_terminal"));
    }

    #[test]
    fn words_about_a_missing_item_do_not_end_a_request() {
        for text in ["Error 404: task not found", "Resource has been deleted"] {
            let tmp = tempfile::tempdir().unwrap();
            let script = format!("#!/bin/sh\necho '{text}' >&2\nexit 1\n");
            let fake = write_fake_gws(tmp.path(), "gws-words", &script);
            sample_record(tmp.path(), OutboxOp::Complete, OutboxStatus::Ready);
            let outcome = task_integrations_drain(
                tmp.path().to_string_lossy().to_string(),
                NOW.to_string(),
                Some(fake.to_string_lossy().to_string()),
            )
            .unwrap();
            assert_eq!((outcome.drained, outcome.failed), (0, 1), "{text}");
            let left = list_records(tmp.path()).unwrap();
            assert_eq!(left[0].status, OutboxStatus::RetryNeeded, "{text}");
        }
    }

    #[test]
    fn recovery_predicate_is_op_aware_for_reopen() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path();
        let note = work.join("tasks/active/task.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        // Reopen prepared + note still done: the local reopen never landed,
        // so the record must be dropped (the done-note predicate that is
        // correct for complete would wrongly mark this ready).
        fs::write(&note, "---\nstatus: done\n---\n").unwrap();
        sample_record(work, OutboxOp::Reopen, OutboxStatus::Prepared);
        let outcome = recover_outbox(work).unwrap();
        assert_eq!(
            outcome,
            OutboxRecovery {
                recovered: 0,
                dropped: 1
            }
        );
        // Reopen prepared + note active: the reopen landed — sync is owed.
        fs::write(&note, "---\nstatus: active\n---\n").unwrap();
        sample_record(work, OutboxOp::Reopen, OutboxStatus::Prepared);
        let outcome = recover_outbox(work).unwrap();
        assert_eq!(
            outcome,
            OutboxRecovery {
                recovered: 1,
                dropped: 0
            }
        );
        assert_eq!(list_records(work).unwrap()[0].status, OutboxStatus::Ready);
    }

    #[test]
    fn recovery_reconciles_prepared_and_syncing_records() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path();
        let note = work.join("tasks/active/task.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(&note, "---\nstatus: active\n---\n# Task").unwrap();

        let syncing = sample_record(work, OutboxOp::Complete, OutboxStatus::Syncing);
        let prepared_not_done = sample_record(work, OutboxOp::Complete, OutboxStatus::Prepared);
        let prepared_done = enqueue_record(
            work,
            OutboxRecordDraft {
                op: OutboxOp::Complete,
                task_path: "tasks/archive/done.md".to_string(),
                google_task_id: "gtask-2".to_string(),
                google_task_list_id: None,
                payload: None,
                status: OutboxStatus::Prepared,
                web_action_id: None,
                calendar_id: None,
                calendar: None,
            },
            NOW,
        )
        .unwrap();
        let done_note = work.join("tasks/archive/done.md");
        fs::create_dir_all(done_note.parent().unwrap()).unwrap();
        fs::write(&done_note, "---\nstatus: done\n---\n# Done").unwrap();

        let outcome = recover_outbox(work).unwrap();
        assert_eq!(outcome.recovered, 2);
        assert_eq!(outcome.dropped, 1);

        let records = list_records(work).unwrap();
        let by_id = |id: &str| records.iter().find(|record| record.id == id).cloned();
        assert_eq!(by_id(&syncing.id).unwrap().status, OutboxStatus::Ready);
        assert_eq!(
            by_id(&prepared_done.id).unwrap().status,
            OutboxStatus::Ready
        );
        assert!(by_id(&prepared_not_done.id).is_none());

        // Missing outbox dir is fine.
        let empty = tempfile::tempdir().unwrap();
        fs::create_dir(empty.path().join(".maru")).unwrap();
        let outcome = recover_outbox(empty.path()).unwrap();
        assert_eq!(
            outcome,
            OutboxRecovery {
                recovered: 0,
                dropped: 0
            }
        );
    }

    #[test]
    fn retry_with_ids_only_requeues_selected() {
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let work = tmp.path();
        let first = sample_record(work, OutboxOp::Complete, OutboxStatus::RetryNeeded);
        let second = sample_record(work, OutboxOp::Reopen, OutboxStatus::RetryNeeded);

        let outcome =
            task_integrations_retry(work_path, Some(vec![first.id.clone()]), NOW.to_string())
                .unwrap();
        assert_eq!(outcome.requeued, 1);
        let records = list_records(work).unwrap();
        let by_id = |id: &str| records.iter().find(|record| record.id == id).unwrap();
        assert_eq!(by_id(&first.id).status, OutboxStatus::Ready);
        assert_eq!(by_id(&second.id).status, OutboxStatus::RetryNeeded);
    }

    fn upsert_record(work: &Path, google_task_id: &str) -> OutboxRecord {
        fs::create_dir_all(work.join(".maru")).unwrap();
        let note = work.join("tasks/active/task.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        let link = match google_task_id {
            "" => String::new(),
            id => format!("googleTaskId: {id}\n"),
        };
        fs::write(
            &note,
            format!("---\nstatus: active\nowner: Luca\n{link}---\n# Ship it\n"),
        )
        .unwrap();
        enqueue_record(
            work,
            OutboxRecordDraft {
                op: OutboxOp::Upsert,
                task_path: "tasks/active/task.md".to_string(),
                google_task_id: google_task_id.to_string(),
                google_task_list_id: Some("list-7".to_string()),
                payload: Some(UpsertPayload {
                    title: "Ship it".to_string(),
                    notes: "File: tasks/active/task.md".to_string(),
                    due: Some("2026-08-31T00:00:00.000Z".to_string()),
                }),
                status: OutboxStatus::Ready,
                web_action_id: Some("wa-1".to_string()),
                calendar_id: None,
                calendar: None,
            },
            NOW,
        )
        .unwrap()
    }

    #[test]
    fn upsert_write_back_preserves_unrelated_edits_and_rejects_rebinding() {
        use crate::atomic_file::{phase08_06::Home, PathTransactionTestHook};
        let home = Home::new();
        for binding in ["", "googleTaskId: other\n", "googleTaskListId: other\n"] {
            let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
            let root = tmp.path();
            let record = upsert_record(root, "");
            let note = root.join(&record.task_path);
            let edit = format!(
                "---\nstatus: active\nowner: New\ngoogleTaskInsert: {}\n{binding}---\n# Ship it\nNew text\n",
                record.id
            );
            let (changed, content) = (note.clone(), edit.clone());
            let _hook = PathTransactionTestHook::new(
                root.to_path_buf(),
                "provider-return:task_integrations_drain",
                move || fs::write(&changed, &content).unwrap(),
            );
            let fake = write_fake_gws(
                root,
                "fixture-gws",
                "#!/bin/sh\necho '{\"id\":\"created-once\"}'\n",
            );
            let result = task_integrations_drain(
                root.to_string_lossy().into_owned(),
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
            );
            let stored = read_record(root, &record.id).unwrap();
            let actual = fs::read_to_string(&note).unwrap();
            assert_eq!(stored.google_task_id, "created-once");
            if binding.is_empty() {
                assert_eq!(result.unwrap().drained, 1);
                assert_eq!(stored.status, OutboxStatus::Synced);
                assert!(actual.contains("owner: New") && actual.contains("New text"));
                assert!(actual.contains("created-once") && actual.contains("list-7"));
            } else {
                assert!(result.unwrap_err().contains("task_conflict:"));
                assert_eq!(stored.status, OutboxStatus::AuthBlocked);
                assert_eq!(actual, edit);
            }
        }
    }

    #[test]
    fn calendar_write_back_preserves_unrelated_edits_and_rejects_rebinding() {
        use crate::atomic_file::{phase08_06::Home, PathTransactionTestHook};
        let home = Home::new();
        for (delete, rebind) in [(false, false), (true, false), (false, true), (true, true)] {
            let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
            let root = tmp.path();
            let mut record = upsert_record(root, if delete { "event-A" } else { "" });
            record.op = if delete {
                OutboxOp::CalendarDelete
            } else {
                OutboxOp::CalendarUpsert
            };
            record.web_action_id = None;
            record.google_task_list_id = None;
            record.payload = None;
            record.calendar_id = Some("primary".into());
            record.calendar = (!delete).then(|| CalendarPayload {
                summary: "Test event".into(),
                start_iso: NOW.into(),
                end_iso: "2026-07-21T10:00:00+09:00".into(),
                time_zone: "Asia/Seoul".into(),
            });
            write_record(root, &record).unwrap();
            let note = root.join(&record.task_path);
            let event = if delete {
                "calendarEventId: event-A\n"
            } else {
                ""
            };
            // The note asks for the event, or no longer does when it is deleted.
            let times = if delete {
                String::new()
            } else {
                format!("title: Test event\ncalendarStart: {NOW}\ntimezone: Asia/Seoul\n")
            };
            let initial =
                format!("---\nstatus: active\n{times}calendarId: primary\n{event}---\nOld text\n");
            fs::write(&note, &initial).unwrap();
            let mut edit = initial.replace("Old text", "New text");
            if !delete {
                let line = format!("calendarEventInsert: {}\ncalendarId", record.id);
                edit = edit.replace("calendarId", &line);
            }
            if rebind {
                edit = edit.replace("primary", "other");
            }
            let (changed, content) = (note.clone(), edit.clone());
            let _hook = PathTransactionTestHook::new(
                root.to_path_buf(),
                "provider-return:task_integrations_drain",
                move || fs::write(&changed, &content).unwrap(),
            );
            let fake = write_fake_gws(
                root,
                "fixture-gws",
                "#!/bin/sh\necho '{\"id\":\"event-A\"}'\n",
            );
            let result = task_integrations_drain(
                root.to_string_lossy().into_owned(),
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
            );
            let actual = fs::read_to_string(&note).unwrap();
            if rebind {
                assert!(result.unwrap_err().contains("task_conflict:"));
                assert_eq!(actual, edit);
            } else {
                assert_eq!(result.unwrap().drained, 1);
                assert!(actual.contains("New text"), "delete {delete}: {actual}");
                assert_eq!(actual.contains("calendarEventId: event-A"), !delete);
                assert_eq!(actual.contains("calendarId: primary"), !delete);
            }
        }
    }

    #[test]
    fn upsert_args_insert_without_an_id_and_patch_with_one() {
        let tmp = tempfile::tempdir().unwrap();
        let mut record = upsert_record(tmp.path(), "");
        let args = gws_args(&record);
        assert_eq!(
            args,
            vec![
                "tasks",
                "tasks",
                "insert",
                "--params",
                r#"{"tasklist":"list-7"}"#,
                "--json",
                r#"{"due":"2026-08-31T00:00:00.000Z","notes":"File: tasks/active/task.md","title":"Ship it"}"#,
                "--format",
                "json"
            ]
        );
        // Once the task exists, converge with patch — never a second insert.
        record.google_task_id = "g-new".to_string();
        let args = gws_args(&record);
        assert_eq!(args[2], "patch");
        assert!(args.contains(&r#"{"task":"g-new","tasklist":"list-7"}"#.to_string()));
    }

    #[test]
    fn a_cleared_due_is_sent_as_null_on_patch_but_omitted_on_insert() {
        let tmp = tempfile::tempdir().unwrap();
        let mut record = upsert_record(tmp.path(), "");
        record.payload.as_mut().unwrap().due = None;
        // Insert: nothing to clear, so `due` stays out of the body.
        assert_eq!(
            upsert_body(&record, false),
            r#"{"notes":"File: tasks/active/task.md","title":"Ship it"}"#
        );
        // Patch: tasks.patch leaves an omitted field unchanged, so a due date
        // the note no longer has must be cleared explicitly.
        record.google_task_id = "g-new".to_string();
        assert_eq!(
            upsert_body(&record, true),
            r#"{"due":null,"notes":"File: tasks/active/task.md","title":"Ship it"}"#
        );
        assert!(gws_args(&record).contains(
            &r#"{"due":null,"notes":"File: tasks/active/task.md","title":"Ship it"}"#.to_string()
        ));
    }

    #[test]
    fn upsert_patch_against_a_missing_task_is_held_instead_of_discharged() {
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let log = tmp.path().join("gws-args.log");
        // 404 on patch; an insert would succeed, and must not run.
        let fake = write_fake_gws(
            tmp.path(),
            "gws-404-then-ok",
            &format!(
                "#!/bin/sh\necho \"$@\" >> {log}\nif echo \"$@\" | grep -q patch; then echo '{{\"error\":{{\"code\":404,\"message\":\"task not found\"}}}}'; exit 1; fi\necho '{{\"id\":\"g-recreated\"}}'\nexit 0\n",
                log = log.display()
            ),
        );
        upsert_record(tmp.path(), "g-stale");
        let raw =
            "---\nstatus: active\ngoogleTaskId: g-stale\ngoogleTaskListId: list-7\n---\n# Ship it\n";
        fs::write(tmp.path().join("tasks/active/task.md"), raw).unwrap();

        // The op is NOT satisfied by the task being gone, so the record survives
        // with its ID, and each later try is the same update.
        for now in [NOW, "2026-07-21T09:05:00+09:00"] {
            let outcome = task_integrations_drain(
                work_path.clone(),
                now.to_string(),
                Some(fake.to_string_lossy().to_string()),
            )
            .unwrap();
            assert_eq!((outcome.drained, outcome.failed), (0, 1));
            let record = &stored_requests(work_path.clone()).unwrap()[0];
            assert_eq!(record.status, OutboxStatus::RetryNeeded);
            assert_eq!(record.google_task_id, "g-stale");
            let reason = record.last_error.as_deref().unwrap();
            assert!(reason.starts_with("item_not_found: "), "{reason}");
        }
        let note = fs::read_to_string(tmp.path().join("tasks/active/task.md")).unwrap();
        assert_eq!(note, raw);
        let logged = fs::read_to_string(&log).unwrap();
        assert_eq!(logged.matches("tasks tasks patch").count(), 2, "{logged}");
        assert!(!logged.contains("tasks tasks insert"), "{logged}");
    }

    #[test]
    fn a_404_on_an_insert_discharges_the_record() {
        // The tasklist itself is gone, so the record must not retry forever.
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let fake = write_fake_gws(
            tmp.path(),
            "gws-404",
            "#!/bin/sh\necho '{\"error\":{\"code\":404,\"message\":\"tasklist not found\"}}'\nexit 1\n",
        );
        upsert_record(tmp.path(), "");

        let outcome = task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        // Nothing was created, so the run says so with Google's answer.
        assert_eq!((outcome.drained, outcome.failed), (0, 1));
        assert_eq!(outcome.refused[0].rel_path, "tasks/active/task.md");
        assert!(outcome.refused[0].reason.contains("tasklist not found"));
        assert!(list_records(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn upsert_create_writes_the_returned_id_back_into_the_note() {
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let fake = write_fake_gws(
            tmp.path(),
            "gws-insert",
            "#!/bin/sh\necho '{\"id\":\"g-new\",\"title\":\"Ship it\"}'\nexit 0\n",
        );
        upsert_record(tmp.path(), "");

        let outcome = task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(outcome.drained, 1);

        let record = &stored_requests(work_path.clone()).unwrap()[0];
        assert_eq!(record.status, OutboxStatus::Synced);
        assert_eq!(record.google_task_id, "g-new");
        // The note now carries both provider ids, unknown keys intact.
        let raw = fs::read_to_string(tmp.path().join("tasks/active/task.md")).unwrap();
        assert!(raw.contains("googleTaskId: g-new"));
        assert!(raw.contains("googleTaskListId: list-7"));
        assert!(raw.contains("owner: Luca"));
        assert!(raw.contains("# Ship it"));

        // Idempotent: nothing is due, so no second insert.
        let second = task_integrations_drain(
            work_path,
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(second.drained, 0);
    }

    #[test]
    fn phase08_12_outbox_success_without_id_is_manual_only_and_never_reinserts() {
        use crate::atomic_file::phase08_06::{run, Home};
        let home = Home::new();
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        let root = tmp.path();
        let work_path = root.to_string_lossy().into_owned();
        let trace = root.join("calls");
        let fake = write_fake_gws(
            root,
            "gws-empty",
            &format!(
                "#!/bin/sh\necho call >> '{}'\necho '{{}}'\n",
                trace.display()
            ),
        );
        let queued = upsert_record(root, "");
        let outcome = run(ipc::task_integrations_drain(
            work_path.clone(),
            NOW.into(),
            Some(fake.to_string_lossy().into_owned()),
            None,
        ))
        .unwrap();
        assert_eq!(outcome.blocked, 1);
        assert_eq!(outcome.drained, 0);
        let record = read_record(root, &queued.id).unwrap();
        assert_eq!(record.status, OutboxStatus::AuthBlocked);
        assert!(record.google_task_id.is_empty());
        assert!(record
            .last_error
            .as_deref()
            .unwrap()
            .starts_with(PROVIDER_OUTCOME_UNKNOWN));
        assert!(run(ipc::task_integrations_retry(
            work_path.clone(),
            None,
            NOW.into()
        ))
        .unwrap_err()
        .starts_with("provider_outcome_requires_reconciliation:"));
        assert_eq!(
            run(ipc::task_integrations_drain(
                work_path,
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
                None
            ))
            .unwrap()
            .drained,
            0
        );
        assert_eq!(fs::read_to_string(trace).unwrap().lines().count(), 1);
    }

    #[test]
    fn upsert_update_persists_the_resolved_list_id_but_rewrites_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let log = tmp.path().join("gws-args.log");
        let fake = write_fake_gws(
            tmp.path(),
            "gws-patch",
            &format!(
                "#!/bin/sh\necho \"$@\" >> {}\necho '{{\"id\":\"g-old\"}}'\nexit 0\n",
                log.display()
            ),
        );
        // The note names the task but not its list: the patch targets the
        // resolved list, so the note has to learn it or a later
        // complete/reopen falls back to @default and touches the wrong list.
        upsert_record(tmp.path(), "g-old");

        task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();

        assert!(fs::read_to_string(&log)
            .unwrap()
            .contains("tasks tasks patch"));
        assert_eq!(
            stored_requests(work_path.clone()).unwrap()[0].google_task_id,
            "g-old"
        );
        let note = tmp.path().join("tasks/active/task.md");
        let raw = fs::read_to_string(&note).unwrap();
        assert!(raw.contains("googleTaskId: g-old"), "{raw}");
        assert!(raw.contains("googleTaskListId: list-7"), "{raw}");
        assert!(raw.contains("owner: Luca"));

        // Nothing owed the second time: the note is left byte-identical.
        let before = raw;
        task_integrations_retry(work_path.clone(), None, NOW.to_string()).unwrap();
        task_integrations_drain(
            work_path,
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&note).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn an_unwritten_provider_id_keeps_the_record_recoverable() {
        use std::os::unix::fs::PermissionsExt;

        // If the note never receives googleTaskId, a later web upsert would
        // treat the task as new and create a duplicate. The record therefore
        // stays retryable until the write-back lands. The id is already on the
        // record, so the retry only writes it and makes no call.
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let log = tmp.path().join("gws-args.log");
        let fake = write_fake_gws(
            tmp.path(),
            "gws-insert",
            &format!(
                "#!/bin/sh\necho \"$@\" >> {}\nchmod 500 {}\necho '{{\"id\":\"g-new\"}}'\nexit 0\n",
                log.display(),
                tmp.path().join("tasks/active").display()
            ),
        );
        upsert_record(tmp.path(), "");
        // The note stops being writable while the call runs.
        let note = tmp.path().join("tasks/active/task.md");

        let outcome = task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(outcome.failed, 1);
        assert_eq!(outcome.drained, 0);
        let record = &stored_requests(work_path.clone()).unwrap()[0];
        assert_eq!(record.status, OutboxStatus::RetryNeeded);
        // The provider id is held on the record, so nothing is lost...
        assert_eq!(record.google_task_id, "g-new");
        assert!(record
            .last_error
            .as_deref()
            .unwrap()
            .starts_with("write_back_failed"));

        // ...and the retry writes it without a second insert.
        fs::set_permissions(note.parent().unwrap(), fs::Permissions::from_mode(0o700)).unwrap();
        let logging = fs::read_to_string(&fake).unwrap();
        crate::test_support::write_executable_fixture(
            &fake,
            logging.replace("chmod 500", "chmod 700"),
            0o755,
        )
        .unwrap();
        let outcome = task_integrations_drain(
            work_path.clone(),
            "2026-07-21T09:05:00+09:00".to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        assert_eq!(outcome.drained, 1);
        assert_eq!(
            stored_requests(work_path).unwrap()[0].status,
            OutboxStatus::Synced
        );
        assert!(fs::read_to_string(&note)
            .unwrap()
            .contains("googleTaskId: g-new"));
        let logged = fs::read_to_string(&log).unwrap();
        assert_eq!(
            logged.matches("insert").count(),
            1,
            "exactly one insert: {logged}"
        );
        assert!(!logged.contains("tasks tasks patch"), "{logged}");
    }

    #[test]
    fn a_relinked_note_is_never_overwritten_by_a_stale_record() {
        // The payload is snapshotted when the receipt is applied, so the note
        // can be relinked before the drain. Overwriting would replace the
        // newer linkage with a stale one and orphan a real Google task.
        let tmp = tempfile::tempdir().unwrap();
        let work_path = tmp.path().to_string_lossy().to_string();
        let fake = write_fake_gws(
            tmp.path(),
            "gws-patch",
            "#!/bin/sh\n: > \"$(dirname \"$0\")/called\"\necho '{\"id\":\"g-old\"}'\nexit 0\n",
        );
        upsert_record(tmp.path(), "g-old");
        let note = tmp.path().join("tasks/active/task.md");
        fs::write(
            &note,
            "---\nstatus: active\ngoogleTaskId: g-relinked\ngoogleTaskListId: list-9\n---\n# Ship it\n",
        )
        .unwrap();
        let before = fs::read_to_string(&note).unwrap();

        let outcome = task_integrations_drain(
            work_path.clone(),
            NOW.to_string(),
            Some(fake.to_string_lossy().to_string()),
        )
        .unwrap();
        // No note names the old task any more, so nothing is left to send.
        assert_eq!((outcome.drained, outcome.failed), (1, 0));
        assert!(!tmp.path().join("called").exists());
        assert_eq!(fs::read_to_string(&note).unwrap(), before);
        let record = &stored_requests(work_path).unwrap()[0];
        assert_eq!(record.status, OutboxStatus::Synced);
    }

    #[cfg(unix)]
    #[test]
    fn a_repeatedly_unwritable_note_backs_off_instead_of_patching_every_minute() {
        // Regression: resetting `attempts` on provider success made every
        // write-back failure look like attempt 1, pinning nextRetryAt one
        // minute out forever and hammering the provider at that interval.
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("tasks/active");
        let log = tmp.path().join("gws-args.log");
        let work_path = tmp.path().to_string_lossy().to_string();
        let fake = write_fake_gws(
            tmp.path(),
            "gws-patch",
            &format!(
                "#!/bin/sh\necho \"$@\" >> {}\nchmod 500 {}\necho '{{\"id\":\"g-old\"}}'\nexit 0\n",
                log.display(),
                folder.display()
            ),
        );
        // The note names no list, so Maru has one to write after each call. It
        // cannot: the provider call keeps succeeding, the local follow-up fails.
        upsert_record(tmp.path(), "g-old");

        for (at, expected_attempts, expected_retry) in [
            (NOW, 1, "2026-07-21T09:01:00+09:00"),
            ("2026-07-21T09:01:00+09:00", 2, "2026-07-21T09:06:00+09:00"),
            ("2026-07-21T09:06:00+09:00", 3, "2026-07-21T09:21:00+09:00"),
            ("2026-07-21T09:21:00+09:00", 4, "2026-07-21T10:21:00+09:00"),
        ] {
            let outcome = task_integrations_drain(
                work_path.clone(),
                at.to_string(),
                Some(fake.to_string_lossy().to_string()),
            )
            .unwrap();
            assert_eq!(outcome.failed, 1, "at {at}");
            let record = &stored_requests(work_path.clone()).unwrap()[0];
            assert_eq!(record.attempts, expected_attempts, "at {at}");
            assert_eq!(
                record.next_retry_at.as_deref(),
                Some(expected_retry),
                "at {at}"
            );
            let reason = record.last_error.as_deref().unwrap();
            assert!(reason.starts_with("write_back_failed"), "at {at}: {reason}");
            let calls = fs::read_to_string(&log).unwrap();
            let patches = calls.matches("tasks tasks patch").count();
            assert_eq!(patches, expected_attempts as usize, "at {at}: {calls}");
        }
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn reopen_has_to_follow_matches_by_google_task_id() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path();
        assert!(!reopen_has_to_follow(work, "gtask-1").unwrap());
        sample_record(work, OutboxOp::Complete, OutboxStatus::Synced);
        assert!(reopen_has_to_follow(work, "gtask-1").unwrap());
        assert!(!reopen_has_to_follow(work, "gtask-other").unwrap());
    }
    #[test]
    fn phase08_12_outbox_all_wrappers_yield_in_polling_task_and_keep_legacy_errors() {
        use crate::atomic_file::phase08_06::{boundary, run, Home};
        let home = Home::new();
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        let root = tmp.path();
        let w = root.to_string_lossy().into_owned();
        boundary(
            root.to_path_buf(),
            "task_integrations_drain",
            ipc::task_integrations_drain(
                w.clone(),
                NOW.into(),
                Some(root.join("never-gws").to_string_lossy().into_owned()),
                None,
            ),
        );
        boundary(
            root.to_path_buf(),
            "task_integrations_retry",
            ipc::task_integrations_retry(w.clone(), None, NOW.into()),
        );
        boundary(
            root.to_path_buf(),
            "read_task_integrations",
            ipc::read_task_integrations(w.clone()),
        );
        assert!(
            run(ipc::task_integrations_retry(w.clone(), None, "bad".into()))
                .unwrap_err()
                .starts_with("now_iso must be RFC3339:")
        );
        let record = sample_record(root, OutboxOp::Complete, OutboxStatus::AuthBlocked);
        assert_eq!(
            run(ipc::read_task_integrations(w.clone())).unwrap().records[0].id,
            record.id
        );
        assert_eq!(
            run(ipc::task_integrations_retry(
                w.clone(),
                Some(vec![record.id]),
                NOW.into()
            ))
            .unwrap()
            .requeued,
            1
        );
        let fake = write_fake_gws(root, "fixture-gws", "#!/bin/sh\necho '{}'\n");
        assert_eq!(resolve_gws(Some(fake.to_str().unwrap())).unwrap(), fake);
        assert_eq!(
            run(ipc::task_integrations_drain(
                w,
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
                None
            ))
            .unwrap()
            .drained,
            1
        );
    }

    #[test]
    fn phase08_12_outbox_provider_overlap_has_one_external_effect_and_recovery_skips_owner() {
        use crate::atomic_file::phase08_06::{run, Held, Home};
        let home = Home::new();
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        let root = tmp.path();
        let w = root.to_string_lossy().into_owned();
        let record = upsert_record(root, "");
        let trace = root.join("calls");
        let fake = write_fake_gws(
            root,
            "fixture-gws",
            &format!(
                "#!/bin/sh\nprintf 'call\\n' >> '{}'\necho '{{\"id\":\"created-once\"}}'\n",
                trace.display()
            ),
        );
        assert_eq!(resolve_gws(Some(fake.to_str().unwrap())).unwrap(), fake);
        let held = Held::new(
            root.to_path_buf(),
            "provider-return:task_integrations_drain",
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let first_w = w.clone();
        let first_fake = fake.clone();
        tauri::async_runtime::spawn(async move {
            tx.send(
                ipc::task_integrations_drain(
                    first_w,
                    NOW.into(),
                    Some(first_fake.to_string_lossy().into_owned()),
                    None,
                )
                .await,
            )
            .unwrap();
        });
        held.wait();
        assert_eq!(recover_outbox(root).unwrap().recovered, 0);
        #[cfg(not(unix))]
        let duplicate_work = w.clone();
        #[cfg(unix)]
        let duplicate_work = {
            let alias = home.root.path().join("duplicate-work-alias");
            std::os::unix::fs::symlink(root, &alias).unwrap();
            assert_eq!(recover_outbox(&alias).unwrap().recovered, 0);
            alias.to_string_lossy().into_owned()
        };
        let second = run(ipc::task_integrations_drain(
            duplicate_work,
            NOW.into(),
            Some(fake.to_string_lossy().into_owned()),
            None,
        ))
        .unwrap();
        assert_eq!(second.drained, 0);
        assert_eq!(fs::read_to_string(&trace).unwrap().lines().count(), 1);
        // Retry acquires admission during the provider stage; no guard spans it.
        assert_eq!(
            run(ipc::task_integrations_retry(w, None, NOW.into()))
                .unwrap()
                .requeued,
            0
        );
        held.release();
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .drained,
            1
        );
        assert!(!ACTIVE_OUTBOX
            .lock()
            .unwrap()
            .iter()
            .any(|(key, _)| key.starts_with(root)));
        let stored = read_record(root, &record.id).unwrap();
        assert_eq!(stored.status, OutboxStatus::Synced);
        assert_eq!(stored.google_task_id, "created-once");
        assert!(fs::read_to_string(root.join(&stored.task_path))
            .unwrap()
            .contains("created-once"));
    }

    #[test]
    fn phase08_12_outbox_retry_same_target_contention_failed_and_unwind_release() {
        use crate::atomic_file::{
            phase08_06::{run, Held, Home},
            PathTransactionTestHook,
        };
        let home = Home::new();
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        let root = tmp.path();
        let w = root.to_string_lossy().into_owned();
        sample_record(root, OutboxOp::Complete, OutboxStatus::RetryNeeded);
        let held = Held::new(today_dir(root), "admitted");
        let (tx, rx) = std::sync::mpsc::channel();
        let first = w.clone();
        tauri::async_runtime::spawn(async move {
            tx.send(ipc::task_integrations_retry(first, None, NOW.into()).await)
                .unwrap();
        });
        held.wait();
        let waiting = Held::new(root.join(".maru"), "before-atask-lock");
        let (tx2, rx2) = std::sync::mpsc::channel();
        let second = w.clone();
        tauri::async_runtime::spawn(async move {
            tx2.send(ipc::task_integrations_retry(second, None, NOW.into()).await)
                .unwrap();
        });
        waiting.wait();
        waiting.release();
        assert!(rx2.try_recv().is_err());
        held.release();
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .requeued,
            1
        );
        assert_eq!(
            rx2.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .requeued,
            0
        );
        drop(held);
        drop(waiting);
        let hook =
            PathTransactionTestHook::new(today_dir(root), "admitted", || panic!("fixture unwind"));
        assert!(
            run(ipc::task_integrations_retry(w.clone(), None, NOW.into()))
                .unwrap_err()
                .contains("task_failed")
        );
        drop(hook);
        assert_eq!(
            run(ipc::task_integrations_retry(w.clone(), None, NOW.into()))
                .unwrap()
                .requeued,
            0
        );
        let record = sample_record(root, OutboxOp::Complete, OutboxStatus::Ready);
        let fake = write_fake_gws(
            root,
            "fixture-fail",
            "#!/bin/sh\necho 'temporary failure' >&2\nexit 1\n",
        );
        assert_eq!(resolve_gws(Some(fake.to_str().unwrap())).unwrap(), fake);
        assert_eq!(
            run(ipc::task_integrations_drain(
                w.clone(),
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
                None
            ))
            .unwrap()
            .failed,
            2
        );
        assert_eq!(read_record(root, &record.id).unwrap().attempts, 1);
        assert_eq!(
            run(ipc::task_integrations_retry(w, None, NOW.into()))
                .unwrap()
                .requeued,
            2
        );
    }

    #[cfg(unix)]
    #[test]
    fn phase08_12_outbox_real_alias_policy_denies_before_provider_then_releases() {
        use crate::atomic_file::phase08_06::{run, Home};
        use crate::scratchpad::phase08_08::registry;
        let home = Home::new();
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        let root = tmp.path();
        let record = sample_record(root, OutboxOp::Complete, OutboxStatus::AuthBlocked);
        let original = fs::read(record_path(root, &record.id)).unwrap();
        let alias = home.root.path().join("alias");
        std::os::unix::fs::symlink(root, &alias).unwrap();
        let trace = root.join("calls");
        let fake = write_fake_gws(
            root,
            "fixture-gws",
            &format!(
                "#!/bin/sh\necho call >> '{}'\necho '{{}}'\n",
                trace.display()
            ),
        );
        assert_eq!(resolve_gws(Some(fake.to_str().unwrap())).unwrap(), fake);
        for (registered, caller) in [(root, alias.as_path()), (alias.as_path(), root)] {
            for policy in ["readOnly", "delegated"] {
                registry(registered, policy);
                assert!(run(ipc::task_integrations_retry(
                    caller.to_string_lossy().into_owned(),
                    None,
                    NOW.into()
                ))
                .is_err());
                assert!(run(ipc::task_integrations_drain(
                    caller.to_string_lossy().into_owned(),
                    NOW.into(),
                    Some(fake.to_string_lossy().into_owned()),
                    None
                ))
                .is_err());
                assert!(!trace.exists());
                assert_eq!(fs::read(record_path(root, &record.id)).unwrap(), original);
            }
        }
        registry(root, "direct");
        assert_eq!(
            run(ipc::task_integrations_retry(
                root.to_string_lossy().into_owned(),
                None,
                NOW.into()
            ))
            .unwrap()
            .requeued,
            1
        );
    }

    #[test]
    fn phase08_12_outbox_provider_success_is_distinct_from_rejected_local_commit() {
        use crate::atomic_file::{
            phase08_06::{run, Home},
            PathTransactionTestHook,
        };
        use crate::scratchpad::phase08_08::registry;
        let home = Home::new();
        for rejection in ["parent", "policy", "revision", "note"] {
            let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
            let root = tmp.path();
            let record = upsert_record(root, "");
            let work_path = root.to_string_lossy().into_owned();
            let trace = root.join("calls");
            let fake = write_fake_gws(
                root,
                "fixture-gws",
                &format!(
                    "#!/bin/sh\necho \"$3\" >> '{}'\necho '{{\"id\":\"provider-created\"}}'\n",
                    trace.display()
                ),
            );
            let selected = root.to_path_buf();
            let record_id = record.id.clone();
            let hook = PathTransactionTestHook::new(
                root.to_path_buf(),
                "provider-return:task_integrations_drain",
                move || match rejection {
                    "parent" => {
                        fs::rename(selected.join("tasks"), selected.join("moved-tasks")).unwrap()
                    }
                    "policy" => registry(&selected, "readOnly"),
                    "note" => {
                        // Another process can take the workspace lock during the call.
                        let handle = crate::atask_lock::tests::peer_handle(&selected);
                        handle
                            .try_lock()
                            .expect("provider call held the workspace lock");
                        fs::write(
                            selected.join("tasks/active/task.md"),
                            "Concurrent body edit",
                        )
                        .unwrap();
                    }
                    _ => {
                        let mut current = read_record(&selected, &record_id).unwrap();
                        current.attempts = 7;
                        write_record(&selected, &current).unwrap();
                    }
                },
            );
            let err = run(ipc::task_integrations_drain(
                work_path.clone(),
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
                None,
            ))
            .unwrap()
            .error
            .unwrap();
            assert!(
                err.starts_with(PROVIDER_LOCAL_COMMIT_FAILED),
                "{rejection}: {err}"
            );
            drop(hook);
            if rejection == "policy" {
                registry(root, "direct");
            }
            // The next drain may recover durable state, but cannot repeat the effect.
            assert_eq!(
                run(ipc::task_integrations_drain(
                    work_path.clone(),
                    NOW.into(),
                    Some(fake.to_string_lossy().into_owned()),
                    None
                ))
                .unwrap()
                .drained,
                0
            );
            let stored = read_record(root, &record.id).unwrap();
            assert_eq!(stored.status, OutboxStatus::AuthBlocked);
            assert_eq!(
                fs::read_to_string(&trace)
                    .unwrap()
                    .lines()
                    .collect::<Vec<_>>(),
                ["insert"]
            );
            if rejection == "note" {
                assert!(err.contains("task_conflict:"), "{err}");
                assert_eq!(stored.google_task_id, "provider-created");
                assert_eq!(
                    fs::read(root.join("tasks/active/task.md")).unwrap(),
                    b"Concurrent body edit"
                );
            } else if rejection == "parent" {
                assert!(!root.join("tasks").exists());
                assert_eq!(stored.google_task_id, "provider-created");
                fs::rename(root.join("moved-tasks"), root.join("tasks")).unwrap();
                assert_eq!(
                    run(ipc::task_integrations_retry(
                        work_path.clone(),
                        None,
                        NOW.into()
                    ))
                    .unwrap()
                    .requeued,
                    1
                );
                assert_eq!(
                    run(ipc::task_integrations_drain(
                        work_path.clone(),
                        NOW.into(),
                        Some(fake.to_string_lossy().into_owned()),
                        None
                    ))
                    .unwrap()
                    .drained,
                    1
                );
                assert_eq!(
                    fs::read_to_string(&trace)
                        .unwrap()
                        .lines()
                        .collect::<Vec<_>>(),
                    ["insert"]
                );
            } else {
                assert!(stored.google_task_id.is_empty());
                assert!(
                    run(ipc::task_integrations_retry(work_path, None, NOW.into()))
                        .unwrap_err()
                        .starts_with("provider_outcome_requires_reconciliation:")
                );
            }
            assert!(!ACTIVE_OUTBOX
                .lock()
                .unwrap()
                .iter()
                .any(|(key, _)| key.starts_with(root)));
        }
    }

    #[test]
    fn phase08_12_outbox_files_parent_contention_both_orders_never_recreates_parent() {
        use crate::atomic_file::phase08_06::{run, Held, Home};
        let home = Home::new();
        for parent_first in [false, true] {
            let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
            let root = tmp.path();
            let record = sample_record(root, OutboxOp::Complete, OutboxStatus::RetryNeeded);
            let name = root.file_name().unwrap().to_string_lossy().into_owned();
            let renamed = format!("moved-{name}");
            let moved = home.root.path().join(&renamed);
            let w = root.to_string_lossy().into_owned();
            let parent = home.root.path().to_string_lossy().into_owned();
            if parent_first {
                let held = Held::new(root.to_path_buf(), "admitted");
                let first = std::thread::spawn(move || {
                    run(crate::workspace_files::ipc::rename_workspace_entry(
                        parent, name, renamed,
                    ))
                });
                held.wait();
                let waiting = Held::new(today_dir(root), "before-admission");
                let (tx, rx) = std::sync::mpsc::channel();
                let second = std::thread::spawn(move || {
                    tx.send(run(ipc::task_integrations_retry(w, None, NOW.into())))
                        .unwrap();
                });
                waiting.wait();
                waiting.release();
                assert!(rx.try_recv().is_err());
                held.release();
                first.join().unwrap().unwrap();
                assert!(rx
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap()
                    .is_err());
                second.join().unwrap();
                assert_eq!(
                    read_record(&moved, &record.id).unwrap().status,
                    OutboxStatus::RetryNeeded
                );
            } else {
                let held = Held::new(today_dir(root), "admitted");
                let first = std::thread::spawn(move || {
                    run(ipc::task_integrations_retry(w, None, NOW.into()))
                });
                held.wait();
                let waiting = Held::new(root.to_path_buf(), "before-admission");
                let (tx, rx) = std::sync::mpsc::channel();
                let second = std::thread::spawn(move || {
                    tx.send(run(crate::workspace_files::ipc::rename_workspace_entry(
                        parent, name, renamed,
                    )))
                    .unwrap();
                });
                waiting.wait();
                waiting.release();
                assert!(rx.try_recv().is_err());
                held.release();
                assert_eq!(first.join().unwrap().unwrap().requeued, 1);
                rx.recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                second.join().unwrap();
                assert_eq!(
                    read_record(&moved, &record.id).unwrap().status,
                    OutboxStatus::Ready
                );
            }
            assert!(!root.exists());
            fs::remove_dir_all(moved).unwrap();
        }
    }
    #[cfg(unix)]
    #[test]
    fn phase08_12_outbox_record_and_event_alias_retarget_rejects_identical_revision() {
        use crate::atomic_file::{
            phase08_06::{run, Home},
            PathTransactionTestHook,
        };
        let home = Home::new();
        for event_alias in [false, true] {
            let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
            let root = tmp.path();
            let record = sample_record(root, OutboxOp::Complete, OutboxStatus::Ready);
            let events = today_dir(root).join("events");
            fs::create_dir_all(&events).unwrap();
            let event = events.join("2026-07.jsonl");
            fs::write(&event, "original-event\n").unwrap();
            let alternate = root.join("alternate");
            fs::write(&alternate, "original-event\n").unwrap();
            let target = if event_alias {
                event.clone()
            } else {
                record_path(root, &record.id)
            };
            let alternate_hook = alternate.clone();
            let recovery_work = root.to_path_buf();
            let hook = PathTransactionTestHook::new(
                root.to_path_buf(),
                "provider-return:task_integrations_drain",
                move || {
                    if !event_alias {
                        fs::copy(&target, &alternate_hook).unwrap();
                    }
                    fs::remove_file(&target).unwrap();
                    std::os::unix::fs::symlink(&alternate_hook, &target).unwrap();
                    assert_eq!(recover_outbox(&recovery_work).unwrap().recovered, 0);
                },
            );
            let fake = write_fake_gws(root, "fixture-gws", "#!/bin/sh\necho '{}'\n");
            assert_eq!(resolve_gws(Some(fake.to_str().unwrap())).unwrap(), fake);
            let err = run(ipc::task_integrations_drain(
                root.to_string_lossy().into_owned(),
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
                None,
            ))
            .unwrap()
            .error
            .unwrap();
            assert!(
                err.starts_with("provider_succeeded_local_commit_failed:"),
                "{err}"
            );
            assert!(err.contains("alias changed"), "{err}");
            assert_eq!(
                read_record(root, &record.id).unwrap().status,
                if event_alias {
                    OutboxStatus::AuthBlocked
                } else {
                    OutboxStatus::Syncing
                }
            );
            if event_alias {
                assert_eq!(fs::read_to_string(alternate).unwrap(), "original-event\n");
            }
            assert!(!ACTIVE_OUTBOX
                .lock()
                .unwrap()
                .iter()
                .any(|(key, _)| key.starts_with(root)));
            drop(hook);
        }
    }

    #[test]
    fn phase08_12_outbox_provider_unwind_removes_owner_and_reuses_exact_key() {
        use crate::atomic_file::{
            phase08_06::{run, Home},
            PathTransactionTestHook,
        };
        let home = Home::new();
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        let root = tmp.path();
        let record = sample_record(root, OutboxOp::Complete, OutboxStatus::Ready);
        let fake = write_fake_gws(root, "fixture-gws", "#!/bin/sh\necho '{}'\n");
        assert_eq!(resolve_gws(Some(fake.to_str().unwrap())).unwrap(), fake);
        let hook = PathTransactionTestHook::new(
            root.to_path_buf(),
            "provider-return:task_integrations_drain",
            || panic!("fixture provider unwind"),
        );
        assert!(run(ipc::task_integrations_drain(
            root.to_string_lossy().into_owned(),
            NOW.into(),
            Some(fake.to_string_lossy().into_owned()),
            None
        ))
        .unwrap_err()
        .contains("task_failed"));
        drop(hook);
        assert!(!ACTIVE_OUTBOX
            .lock()
            .unwrap()
            .iter()
            .any(|(key, _)| key.starts_with(root)));
        assert_eq!(recover_outbox(root).unwrap().recovered, 1);
        assert_eq!(
            read_record(root, &record.id).unwrap().status,
            OutboxStatus::AuthBlocked
        );
        assert_eq!(
            run(ipc::task_integrations_drain(
                root.to_string_lossy().into_owned(),
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
                None
            ))
            .unwrap()
            .drained,
            0
        );
        assert_eq!(
            run(ipc::task_integrations_retry(
                root.to_string_lossy().into_owned(),
                None,
                NOW.into()
            ))
            .unwrap()
            .requeued,
            1
        );
        assert_eq!(
            run(ipc::task_integrations_drain(
                root.to_string_lossy().into_owned(),
                NOW.into(),
                Some(fake.to_string_lossy().into_owned()),
                None
            ))
            .unwrap()
            .drained,
            1
        );
        assert_eq!(
            read_record(root, &record.id).unwrap().status,
            OutboxStatus::Synced
        );
        assert!(!ACTIVE_OUTBOX
            .lock()
            .unwrap()
            .iter()
            .any(|(key, _)| key.starts_with(root)));
    }
    #[test]
    fn phase08_12_outbox_moved_root_recovers_unknown_insert_as_manual_only() {
        use crate::atomic_file::{
            phase08_06::{run, Home},
            PathTransactionTestHook,
        };
        let home = Home::new();
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        let root = tmp.path();
        let queued = upsert_record(root, "");
        let trace = home.root.path().join("moved-root-calls");
        let fake = write_fake_gws(
            root,
            "fixture-gws",
            &format!(
                "#!/bin/sh\necho call >> '{}'\necho '{{\"id\":\"remote-created\"}}'\n",
                trace.display()
            ),
        );
        let moved = home.root.path().join("moved-root");
        let old = root.to_path_buf();
        let destination = moved.clone();
        let hook = PathTransactionTestHook::new(
            root.to_path_buf(),
            "provider-return:task_integrations_drain",
            move || fs::rename(&old, &destination).unwrap(),
        );
        let err = run(ipc::task_integrations_drain(
            root.to_string_lossy().into_owned(),
            NOW.into(),
            Some(fake.to_string_lossy().into_owned()),
            None,
        ))
        .unwrap()
        .error
        .unwrap();
        assert!(err.starts_with(PROVIDER_LOCAL_COMMIT_FAILED), "{err}");
        assert!(!root.exists());
        drop(hook);
        assert_eq!(recover_outbox(&moved).unwrap().recovered, 1);
        let stored = read_record(&moved, &queued.id).unwrap();
        assert_eq!(stored.status, OutboxStatus::AuthBlocked);
        assert!(stored.google_task_id.is_empty());
        assert!(stored
            .last_error
            .as_deref()
            .unwrap()
            .starts_with(PROVIDER_OUTCOME_UNKNOWN));
        let moved_fake = moved.join("fixture-gws");
        assert_eq!(
            resolve_gws(Some(moved_fake.to_str().unwrap())).unwrap(),
            moved_fake
        );
        assert_eq!(
            run(ipc::task_integrations_drain(
                moved.to_string_lossy().into_owned(),
                NOW.into(),
                Some(moved_fake.to_string_lossy().into_owned()),
                None
            ))
            .unwrap()
            .drained,
            0
        );
        assert!(run(ipc::task_integrations_retry(
            moved.to_string_lossy().into_owned(),
            None,
            NOW.into()
        ))
        .unwrap_err()
        .starts_with("provider_outcome_requires_reconciliation:"));
        assert_eq!(fs::read_to_string(trace).unwrap().lines().count(), 1);
        assert!(!root.exists());
        fs::remove_dir_all(moved).unwrap();
    }
}
