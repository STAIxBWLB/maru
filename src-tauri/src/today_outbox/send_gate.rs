//! The one check between a queued record and Google (#779).
//!
//! Rule 1: a request is sent only when the note, read when the record is
//! claimed, still asks for exactly that request. Rule 2: while the outcome of
//! an insert for a note is unknown, or its new ID is not in the note yet, no
//! other insert is sent for that note. Add an operation or a condition here and
//! never at a call site: both rules broke each time a place had its own check.

use super::*;
use crate::tasks::TaskStatus;
use serde_json::Value as JsonValue;
use std::io::ErrorKind;

pub(super) enum Gate {
    Send,
    /// Another change to the same item is being sent right now.
    Wait,
    /// A newer record or the note itself decides the final state: no call.
    Settle,
    /// The note cannot answer. No call; the text names it and the next step.
    Hold(String),
}

/// The new ID of an insert is not in the note yet. Records from versions
/// without the field are recognised by the error they stored; an interrupted
/// one counts too, because it cannot be told from an unwritten ID.
pub(super) fn link_pending(record: &OutboxRecord) -> bool {
    if !record.op.creates_remote() || record.google_task_id.is_empty() {
        return false;
    }
    record.link_pending.unwrap_or_else(|| {
        record.last_error.as_deref().is_some_and(|error| {
            [
                "write_back_failed",
                PROVIDER_LOCAL_COMMIT_FAILED,
                PROVIDER_OUTCOME_UNKNOWN,
            ]
            .iter()
            .any(|marker| error.starts_with(marker))
        })
    })
}

/// Google may hold an item for this record that no note names yet.
fn unresolved_insert(record: &OutboxRecord) -> bool {
    record.op.creates_remote()
        && record.status != OutboxStatus::Synced
        && if record.google_task_id.is_empty() {
            record.status == OutboxStatus::Syncing || outcome_unknown(record)
        } else {
            link_pending(record)
        }
}

/// `rel_path` is the note at `recorded`, or may be that note after a bucket
/// move, which keeps the file name or adds a number. Too wide on purpose: a
/// match only holds an insert back.
fn may_be_same_note(work: &Path, recorded: &str, rel_path: &str) -> bool {
    if recorded == rel_path {
        return true;
    }
    if fs::symlink_metadata(work.join(recorded)).is_ok() {
        return false;
    }
    let stem = |path: &str| {
        Path::new(path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let (recorded, candidate) = (stem(recorded), stem(rel_path));
    candidate
        .strip_prefix(recorded.as_str())
        .is_some_and(|rest| {
            rest.is_empty()
                || rest.strip_prefix('-').is_some_and(|digits| {
                    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                })
        })
}

/// Rule 2: the record that stops another insert of this kind for this note.
pub(crate) fn blocking_insert<'a>(
    work: &Path,
    records: &'a [OutboxRecord],
    op: OutboxOp,
    rel_path: &str,
    own_id: Option<&str>,
) -> Option<&'a OutboxRecord> {
    records.iter().find(|other| {
        other.op == op
            && Some(other.id.as_str()) != own_id
            && unresolved_insert(other)
            && may_be_same_note(work, &other.task_path, rel_path)
    })
}

/// The header of a note, or `None` when it cannot be parsed. `parse_frontmatter`
/// reports a damaged header as an empty one, which would read as "no link".
fn strict_header(raw: &str) -> Option<JsonValue> {
    if !raw.trim_start_matches('\u{feff}').starts_with("---") {
        return Some(json!({}));
    }
    let (yaml, _) = crate::frontmatter::split_yaml(raw).ok()?;
    let meta = crate::frontmatter::parse_yaml_mapping(yaml).ok()?;
    Some(crate::tasks::normalize_task_frontmatter_aliases(
        crate::tasks::yaml_to_json(&meta),
    ))
}

fn named_id(op: OutboxOp, header: &JsonValue) -> Option<String> {
    if op.is_calendar() {
        crate::calendar_sync::event_id_of(header)
    } else {
        crate::tasks::string_field(header, "googleTaskId")
    }
}

/// The note at the recorded path.
enum Recorded {
    Missing,
    /// It exists, but nobody can tell what it says.
    Unclear(String),
    Note(JsonValue),
}

fn recorded_note(work: &Path, record: &OutboxRecord) -> Recorded {
    match fs::read_to_string(work.join(&record.task_path)) {
        Ok(raw) => match strict_header(&raw) {
            Some(header) => Recorded::Note(header),
            None => Recorded::Unclear("its header between the --- lines is not valid".into()),
        },
        Err(err) if err.kind() == ErrorKind::NotFound => Recorded::Missing,
        Err(err) => Recorded::Unclear(err.to_string()),
    }
}

pub(crate) struct NamingNote {
    pub rel_path: String,
    pub path: PathBuf,
    pub header: JsonValue,
}

/// Every note that names a provider ID, and every note that might but cannot
/// be read. A readable file without the text of the ID cannot name it, so a
/// damaged header elsewhere holds nothing back.
pub(crate) struct NamingNotes {
    pub notes: Vec<NamingNote>,
    pub unclear: Vec<String>,
}

/// Task notes come from the buckets of the record's tasks root, events from
/// every root the calendar sync reads, `.maruignore` or not.
pub(crate) fn notes_naming(work: &Path, op: OutboxOp, task_path: &str, id: &str) -> NamingNotes {
    let mut found = NamingNotes {
        notes: Vec::new(),
        unclear: Vec::new(),
    };
    if id.is_empty() {
        return found;
    }
    let roots: Vec<PathBuf> = if op.is_calendar() {
        crate::today_calendar::COMMITMENT_ROOTS
            .iter()
            .map(|root| work.join(root))
            .collect()
    } else {
        let root = crate::tasks::schedule_task_scope(work, &work.join(task_path), None)
            .map_or_else(|_| work.join("tasks"), |(root, _)| root);
        crate::tasks::TASK_BUCKETS
            .iter()
            .map(|bucket| root.join(bucket.as_str()))
            .collect()
    };
    let rel = |path: &Path| {
        path.strip_prefix(work)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    for root in roots {
        let walk = walkdir::WalkDir::new(&root)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                op.is_calendar() || crate::tasks::should_enter_task_path(entry.path(), &root)
            });
        for entry in walk {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    if err.io_error().map(std::io::Error::kind) != Some(ErrorKind::NotFound) {
                        found.unclear.push(rel(err.path().unwrap_or(&root)));
                    }
                    continue;
                }
            };
            let path = entry.path();
            if !entry.file_type().is_file()
                || !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            {
                continue;
            }
            let raw = match fs::read(path) {
                Ok(raw) => raw,
                Err(err) => {
                    if err.kind() != ErrorKind::NotFound {
                        found.unclear.push(rel(path));
                    }
                    continue;
                }
            };
            if !raw.windows(id.len()).any(|part| part == id.as_bytes()) {
                continue;
            }
            match std::str::from_utf8(&raw).ok().and_then(strict_header) {
                Some(header) if named_id(op, &header).as_deref() == Some(id) => {
                    found.notes.push(NamingNote {
                        rel_path: rel(path),
                        path: path.to_path_buf(),
                        header,
                    });
                }
                Some(_) => {}
                None => found.unclear.push(rel(path)),
            }
        }
    }
    found
}

fn hold_unclear(paths: &[String]) -> Gate {
    Gate::Hold(format!(
        "note_unreadable: Maru cannot read {} and cannot tell whether this change is still wanted, so nothing was sent. Check the permissions and the header of that note; the next sync tries again",
        paths.join(", ")
    ))
}

/// Records of which only the newest may win: complete and reopen set the same
/// field, and every upsert carries the full title, notes and due date.
fn competes(record: &OutboxRecord, other: &OutboxRecord) -> bool {
    match (record.op, other.op) {
        (OutboxOp::Complete | OutboxOp::Reopen, OutboxOp::Complete | OutboxOp::Reopen) => {
            record.google_task_id == other.google_task_id
        }
        // An insert has no task ID yet, so only the note identifies it.
        (OutboxOp::Upsert, OutboxOp::Upsert)
            if record.google_task_id.is_empty() || other.google_task_id.is_empty() =>
        {
            record.task_path == other.task_path
        }
        (OutboxOp::Upsert, OutboxOp::Upsert) => record.google_task_id == other.google_task_id,
        _ => false,
    }
}

/// ponytail: `list_records` skips an unreadable file, so a damaged newer record
/// does not hold an older one back; read strictly if that ever happens. Records
/// created at the same instant are not ordered: only one web batch does that, and
/// it builds every upsert of a note from the same text.
fn order_against(record: &OutboxRecord, records: &[OutboxRecord]) -> Gate {
    let created = |record: &OutboxRecord| DateTime::parse_from_rfc3339(&record.created_at).ok();
    let mut order = Gate::Send;
    for other in records.iter().filter(|other| other.id != record.id) {
        let sending = other.status == OutboxStatus::Syncing;
        if record.op.is_calendar() {
            // Rule 1 reads the wanted state from the note, so events need no
            // newest-wins rule, only one request at a time.
            if sending
                && other.op.is_calendar()
                && !record.google_task_id.is_empty()
                && other.google_task_id == record.google_task_id
            {
                order = Gate::Wait;
            }
            continue;
        }
        if !competes(record, other) {
            continue;
        }
        let (Some(own), Some(at)) = (created(record), created(other)) else {
            continue;
        };
        if at > own && other.status != OutboxStatus::Prepared && !unresolved_insert(record) {
            return Gate::Settle;
        }
        if at < own && sending {
            order = Gate::Wait;
        }
    }
    order
}

/// Decide one record. Call it under the workspace lock, right before the claim.
pub(super) fn check(work: &Path, record: &OutboxRecord) -> Result<Gate, String> {
    let records = list_records(work)?;
    let order = order_against(record, &records);
    if !matches!(order, Gate::Send) {
        return Ok(order);
    }
    Ok(match record.op {
        OutboxOp::Complete | OutboxOp::Reopen => check_status(work, record),
        OutboxOp::Delete => check_task_delete(work, record),
        OutboxOp::CalendarDelete => check_event_delete(work, record),
        OutboxOp::Upsert | OutboxOp::CalendarUpsert if record.google_task_id.is_empty() => {
            check_insert(work, record, &records)
        }
        OutboxOp::Upsert => check_task_update(work, record),
        OutboxOp::CalendarUpsert => check_event_update(work, record),
    })
}

fn check_status(work: &Path, record: &OutboxRecord) -> Gate {
    let found = notes_naming(work, record.op, &record.task_path, &record.google_task_id);
    let root = crate::tasks::schedule_task_scope(work, &work.join(&record.task_path), None)
        .map_or_else(|_| work.join("tasks"), |(root, _)| root);
    let wanted = |note: &NamingNote| {
        let Ok(bucket) = crate::tasks::bucket_from_task_path(&root, &note.path) else {
            return true;
        };
        let closed = matches!(
            crate::tasks::task_status(&note.header, bucket),
            TaskStatus::Done | TaskStatus::Cancelled
        );
        closed == (record.op == OutboxOp::Complete)
    };
    if found.notes.iter().any(wanted) {
        Gate::Send
    } else if !found.unclear.is_empty() {
        hold_unclear(&found.unclear)
    } else if found.notes.is_empty() {
        // A task without a note keeps its queued change.
        Gate::Send
    } else {
        Gate::Settle
    }
}

/// A task is deleted because its note was; a note that names it again, for
/// example one restored from the trash, keeps the task.
fn check_task_delete(work: &Path, record: &OutboxRecord) -> Gate {
    let found = notes_naming(work, record.op, &record.task_path, &record.google_task_id);
    if !found.notes.is_empty() {
        Gate::Settle
    } else if !found.unclear.is_empty() {
        hold_unclear(&found.unclear)
    } else {
        Gate::Send
    }
}

fn check_event_delete(work: &Path, record: &OutboxRecord) -> Gate {
    match crate::calendar_sync::event_is_live(work, &record.google_task_id) {
        Ok(true) => Gate::Settle,
        Ok(false) => Gate::Send,
        Err(unclear) => hold_unclear(&unclear),
    }
}

fn check_insert(work: &Path, record: &OutboxRecord, records: &[OutboxRecord]) -> Gate {
    let recorded = recorded_note(work, record);
    if let Recorded::Note(header) = &recorded {
        if named_id(record.op, header).is_some() {
            return Gate::Settle;
        }
    }
    // Only an ID in the note, above, ends an unknown outcome.
    if outcome_unknown(record) {
        return Gate::Hold(record.last_error.clone().unwrap_or_default());
    }
    let other = blocking_insert(
        work,
        records,
        record.op,
        &record.task_path,
        Some(&record.id),
    );
    if let Some(other) = other {
        if other.status == OutboxStatus::Syncing {
            return Gate::Wait;
        }
        return Gate::Hold(format!(
            "insert_waits: Google may already have an item for {}, so nothing was sent. Settle the older record of {} first, then the next sync tries again",
            record.task_path, other.task_path
        ));
    }
    match recorded {
        Recorded::Unclear(reason) => Gate::Hold(format!(
            "note_unreadable: Maru cannot read {} ({reason}), so nothing was sent. Repair the note; the next sync tries again",
            record.task_path
        )),
        Recorded::Missing if record.op.is_calendar() => Gate::Settle,
        Recorded::Missing => Gate::Hold(format!(
            "note_missing: {} is no longer there, so no task was added. Move the note back to that path to add its task; the next sync tries again",
            record.task_path
        )),
        Recorded::Note(header) if record.op.is_calendar() => event_matches_note(work, record, &header),
        Recorded::Note(header) => {
            let bucket =
                crate::tasks::schedule_task_scope(work, &work.join(&record.task_path), None)
                    .map_or(crate::tasks::TaskBucket::Active, |(_, bucket)| bucket);
            match crate::tasks::task_status(&header, bucket) {
                TaskStatus::Done | TaskStatus::Cancelled => Gate::Settle,
                _ => Gate::Send,
            }
        }
    }
}

fn check_task_update(work: &Path, record: &OutboxRecord) -> Gate {
    let found = notes_naming(work, record.op, &record.task_path, &record.google_task_id);
    let pending = link_pending(record);
    if found
        .notes
        .iter()
        .any(|note| note.rel_path == record.task_path)
    {
        return Gate::Send;
    }
    if !found.notes.is_empty() {
        // The insert already sent this text, and its ID reached the note.
        return if pending { Gate::Settle } else { Gate::Send };
    }
    if !found.unclear.is_empty() {
        return hold_unclear(&found.unclear);
    }
    unnamed_update(work, record, pending)
}

fn check_event_update(work: &Path, record: &OutboxRecord) -> Gate {
    let pending = link_pending(record);
    if let Recorded::Note(header) = recorded_note(work, record) {
        if named_id(record.op, &header).as_deref() == Some(record.google_task_id.as_str()) {
            // Repeats the insert to finish its bookkeeping, even if the text
            // changed since: the next sync compares the note with the ledger.
            return if pending {
                Gate::Send
            } else {
                event_matches_note(work, record, &header)
            };
        }
    }
    if pending {
        let found = notes_naming(work, record.op, &record.task_path, &record.google_task_id);
        if !found.notes.is_empty() {
            return Gate::Settle;
        }
        if !found.unclear.is_empty() {
            return hold_unclear(&found.unclear);
        }
    }
    unnamed_update(work, record, pending)
}

/// An update whose ID no note names. Only an insert that still owes its ID to
/// the note may repeat itself; anything else is a link the person removed.
fn unnamed_update(work: &Path, record: &OutboxRecord, pending: bool) -> Gate {
    match recorded_note(work, record) {
        Recorded::Unclear(reason) => Gate::Hold(format!(
            "note_unreadable: Maru cannot read {} ({reason}), so nothing was sent. Repair the note; the next sync tries again",
            record.task_path
        )),
        Recorded::Note(header) if named_id(record.op, &header).is_none() && pending => Gate::Send,
        Recorded::Missing if pending => Gate::Hold(format!(
            "note_missing: Google has this item as {id}, but {path} is no longer there to be linked. Move the note back, or add {field}: {id} to it",
            id = record.google_task_id,
            path = record.task_path,
            field = if record.op.is_calendar() { "calendarEventId" } else { "googleTaskId" },
        )),
        _ => Gate::Settle,
    }
}

fn event_matches_note(work: &Path, record: &OutboxRecord, header: &JsonValue) -> Gate {
    match crate::calendar_sync::note_still_plans(work, record, header) {
        Ok(true) => Gate::Send,
        Ok(false) => Gate::Settle,
        Err(err) => Gate::Hold(format!(
            "calendar_settings_unreadable: {err}. Nothing was sent; repair workspace.config.yaml, then the next sync tries again"
        )),
    }
}

/// The recorded note names this record's own ID, so no link is owed any more.
pub(super) fn is_linked(work: &Path, record: &OutboxRecord) -> bool {
    !record.google_task_id.is_empty()
        && matches!(recorded_note(work, record), Recorded::Note(header) if named_id(record.op, &header).as_deref() == Some(record.google_task_id.as_str()))
}

/// A held insert ends when the person has written the ID into its note: the
/// next drain then settles it without a call.
pub(super) fn released(work: &Path, record: &OutboxRecord) -> bool {
    record.status == OutboxStatus::AuthBlocked
        && record.op.creates_remote()
        && record.google_task_id.is_empty()
        && outcome_unknown(record)
        && matches!(recorded_note(work, record), Recorded::Note(header) if named_id(record.op, &header).is_some())
}
