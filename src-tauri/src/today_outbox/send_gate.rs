//! The check between a queued insert and Google (#788).
//!
//! Before an insert is sent, its record ID goes into the note as one line. The
//! line moves with the note, so the note itself says that Google may already
//! have its item. A known result removes the line; an unknown one keeps it, and
//! only an ID written into the note ends the wait. Ask here and never at a call
//! site: the rule broke each time a place had its own check.

use super::*;
use serde_json::Value as JsonValue;
use std::cell::OnceCell;
use std::process::{Child, Output, Stdio};

/// A gws call without a result. `started` separates a request that was never
/// made from one that Google may have carried out.
#[derive(Debug)]
pub(crate) struct CallError {
    pub started: bool,
    pub text: String,
}

/// Run gws. `Command::output` reports both failures as one error.
pub(crate) fn run_gws(command: &mut Command) -> Result<Output, CallError> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| CallError {
            started: false,
            text: format!("gws_spawn_failed: {err}"),
        })?;
    collect(child)
}

pub(super) fn collect(child: Child) -> Result<Output, CallError> {
    child.wait_with_output().map_err(|err| CallError {
        started: true,
        text: format!("gws_result_lost: Maru started gws but could not read its result: {err}"),
    })
}

/// What one insert left behind in Google.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InsertOutcome {
    Created(String),
    /// Google holds nothing; the text is the failure.
    NotCreated(String),
    /// Google may hold the item; the text is whatever came back.
    Unknown(String),
}

/// The one rule for every insert, in the outbox and in the day plan. "Not
/// created" needs proof: gws did not start, no connection was made, or gws printed a structured
/// 4xx other than 408. The exit code proves nothing, because the npm launcher
/// of gws ends with 1 as well.
pub(crate) fn insert_outcome(call: &Result<Output, CallError>) -> InsertOutcome {
    let output = match call {
        Ok(output) => output,
        Err(err) if err.started => return InsertOutcome::Unknown(err.text.clone()),
        Err(err) => return InsertOutcome::NotCreated(err.text.clone()),
    };
    let detail = output_detail(output);
    if output.status.success() {
        return match task_id_from_stdout(&output.stdout) {
            Some(id) => InsertOutcome::Created(id),
            None => InsertOutcome::Unknown(detail),
        };
    }
    let refused = crate::gmail_gws::gws_error_code(&detail)
        .is_some_and(|code| (400..500).contains(&code) && code != 408);
    if refused || detail.contains("client error (Connect)") {
        InsertOutcome::NotCreated(detail)
    } else {
        InsertOutcome::Unknown(detail)
    }
}

/// Both streams of a finished gws call: the label is on stderr, the JSON on stdout.
/// A failed call always has a text, or its request would show no reason.
pub(crate) fn output_detail(output: &Output) -> String {
    let detail = [output.stderr.as_slice(), output.stdout.as_slice()]
        .into_iter()
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_string())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if output.status.success() || !without_gws_banner(&detail).trim().is_empty() {
        return detail;
    }
    let ended = if detail.is_empty() {
        "gws ended without any output"
    } else {
        "gws ended without a reason"
    };
    // The banner stays: it holds the request until the person has looked.
    format!("{detail}\n{ended} ({}). {GWS_SILENT_HINT}", output.status)
        .trim_start()
        .to_string()
}

/// The app that holds the item, and the note field for its ID.
fn target(op: OutboxOp) -> (&'static str, &'static str) {
    if op.is_calendar() {
        ("Google Calendar", "calendarEventId")
    } else {
        ("Google Tasks", "googleTaskId")
    }
}

/// The note field that carries the record ID of an insert.
fn request_key(op: OutboxOp) -> &'static str {
    if op.is_calendar() {
        "calendarEventInsert"
    } else {
        "googleTaskInsert"
    }
}

/// Stored before the call and kept while the result is unknown.
pub(super) fn unknown_insert_text(record: &OutboxRecord, detail: &str) -> String {
    let (app, field) = target(record.op);
    let text = format!(
        "{PROVIDER_OUTCOME_UNKNOWN} Google may have created this item. Look for it in {app}, and create it there if it is missing. Then write its ID as {field} into the note with the line \"{key}: {id}\" (add that line if no note has it) and sync again; Maru does not send this insert again",
        key = request_key(record.op),
        id = record.id,
    );
    if detail.is_empty() {
        text
    } else {
        format!("{text}: {detail}")
    }
}

pub(super) fn outcome_unknown(record: &OutboxRecord) -> bool {
    record
        .last_error
        .as_deref()
        .is_some_and(|error| error.starts_with(PROVIDER_OUTCOME_UNKNOWN))
}

/// An insert Google may have carried out, without an ID to prove it.
pub(super) fn insert_unconfirmed(record: &OutboxRecord) -> bool {
    record.op.creates_remote() && needs_check(record)
}

/// Google may have carried out this request, and no ID says which item it is.
/// Older versions stored a failed local save this way as well.
pub(super) fn needs_check(record: &OutboxRecord) -> bool {
    record.google_task_id.trim().is_empty()
        && record.last_error.as_deref().is_some_and(|error| {
            error.starts_with(PROVIDER_OUTCOME_UNKNOWN)
                || error.starts_with(PROVIDER_LOCAL_COMMIT_FAILED)
        })
}

/// The new ID of an insert is not in the note yet. Records from versions
/// without the field are recognised by the error they stored; an interrupted
/// one counts too, because it cannot be told from an unwritten ID.
pub(super) fn link_pending(record: &OutboxRecord) -> bool {
    if !record.op.creates_remote() || record.google_task_id.is_empty() {
        return false;
    }
    record.link_pending.unwrap_or_else(|| {
        outcome_unknown(record)
            || record.last_error.as_deref().is_some_and(|error| {
                error.starts_with("write_back_failed")
                    || error.starts_with(PROVIDER_LOCAL_COMMIT_FAILED)
            })
    })
}

/// Google may hold an item for this record that no note names yet.
fn unresolved_insert(record: &OutboxRecord) -> bool {
    record.op.creates_remote()
        && record.status != OutboxStatus::Synced
        && (insert_unconfirmed(record) || link_pending(record))
}

/// `rel_path` is the note at `recorded`, or may be that note after bucket moves,
/// which keep the file name or add a number each time. Only for a record that no
/// note names, as older versions left them. Too wide on purpose: a match only
/// holds an insert back.
fn may_be_same_note(recorded: &str, rel_path: &str) -> bool {
    if recorded == rel_path {
        return true;
    }
    let stem = |path: &str| {
        Path::new(path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    stem(rel_path)
        .strip_prefix(stem(recorded).as_str())
        .is_some_and(|rest| {
            rest.is_empty()
                || rest.strip_prefix('-').is_some_and(|numbers| {
                    numbers.split('-').all(|number| {
                        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
                    })
                })
        })
}

/// The Google ID a note names, with the list or calendar it is in.
struct Link {
    id: String,
    container: Option<String>,
}

fn header_of(raw: &str) -> JsonValue {
    crate::tasks::yaml_to_json(&parse_frontmatter(raw).meta)
}

/// The header of a note, null when it cannot be read.
fn read_header(path: &Path) -> JsonValue {
    fs::read_to_string(path)
        .map(|raw| header_of(&raw))
        .unwrap_or_default()
}

fn request_in(op: OutboxOp, header: &JsonValue) -> Option<String> {
    crate::tasks::string_field(header, request_key(op))
}

fn link_in(op: OutboxOp, header: &JsonValue) -> Option<Link> {
    let field = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| crate::tasks::string_field(header, key))
    };
    let (id, container) = if op.is_calendar() {
        (
            field(&["calendarEventId", "calendar_event_id"]),
            field(&["calendarId", "calendar_id"]),
        )
    } else {
        (field(&["googleTaskId"]), field(&["googleTaskListId"]))
    };
    Some(Link { id: id?, container })
}

/// Why a note waits for an insert that is still being sent. What to do about an
/// unknown result is said once there is one.
fn no_result_yet(other: &OutboxRecord, rel_path: &str) -> String {
    format!(
        "insert_waits: {rel_path} waits for the request \"{key}: {id}\" of {path}, which has no result yet, so nothing was sent. The next sync tries again",
        key = request_key(other.op),
        id = other.id,
        path = other.task_path,
    )
}

struct Notes {
    /// Path and header of every note.
    headers: Vec<(String, JsonValue)>,
    /// Path and error of every note or folder that could not be read.
    unread: Vec<(String, String)>,
    /// False when a folder could not be listed.
    complete: bool,
}

/// The outbox records next to the notes that carry them. The notes are read
/// once, and only when a record needs them.
pub(crate) struct InsertGuard<'a> {
    work: &'a Path,
    records: &'a [OutboxRecord],
    notes: OnceCell<Notes>,
}

impl<'a> InsertGuard<'a> {
    pub(crate) fn new(work: &'a Path, records: &'a [OutboxRecord]) -> Self {
        Self {
            work,
            records,
            notes: OnceCell::new(),
        }
    }

    fn notes(&self) -> &Notes {
        self.notes.get_or_init(|| {
            // Every caller reads the same folders, also one that asks about a
            // single record.
            let stored = list_records(self.work).unwrap_or_default();
            let mut roots = std::collections::BTreeSet::from(["calendar", "tasks"]);
            roots.extend(
                self.records
                    .iter()
                    .chain(&stored)
                    .filter(|record| record.op.creates_remote())
                    .filter_map(|record| record.task_path.split('/').next()),
            );
            let mut notes = Notes {
                headers: Vec::new(),
                unread: Vec::new(),
                complete: true,
            };
            let rel = |path: &Path| {
                let rel = path.strip_prefix(self.work).unwrap_or(path);
                rel.to_string_lossy().replace('\\', "/")
            };
            for root in roots.into_iter().map(|root| self.work.join(root)) {
                if fs::symlink_metadata(&root).is_err() {
                    continue;
                }
                for entry in walkdir::WalkDir::new(root) {
                    let entry = match entry {
                        Ok(entry) => entry,
                        Err(err) => {
                            notes.complete = false;
                            let path = err.path().map(rel).unwrap_or_default();
                            let cause = err.io_error().map(ToString::to_string);
                            let cause = cause.unwrap_or_else(|| err.to_string());
                            notes.unread.push((path, cause));
                            continue;
                        }
                    };
                    let path = entry.path();
                    if entry.file_type().is_dir() || !crate::tasks::is_markdown(path) {
                        continue;
                    }
                    let header = match fs::read_to_string(path) {
                        Ok(raw) => header_of(&raw),
                        Err(err) => {
                            if err.kind() != std::io::ErrorKind::NotFound {
                                notes.unread.push((rel(path), err.to_string()));
                            }
                            JsonValue::Null
                        }
                    };
                    notes.headers.push((rel(path), header));
                }
            }
            notes
        })
    }

    /// The notes with the line of this record.
    fn carriers(&self, record: &OutboxRecord) -> Vec<&(String, JsonValue)> {
        self.notes()
            .headers
            .iter()
            .filter(|(_, header)| {
                request_in(record.op, header).as_deref() == Some(record.id.as_str())
            })
            .collect()
    }

    /// The notes Maru may write once the result of their insert is known. They
    /// can be outside the folder of the record.
    pub(super) fn unresolved_carriers(&self) -> Vec<&str> {
        self.records
            .iter()
            .filter(|record| unresolved_insert(record))
            .flat_map(|record| self.carriers(record))
            .map(|(rel, _)| rel.as_str())
            .collect()
    }

    /// Why no insert of this kind may be sent for this note, with the next step.
    pub(crate) fn blocker(
        &self,
        op: OutboxOp,
        rel_path: &str,
        own_id: Option<&str>,
    ) -> Option<String> {
        // Its own line allows the insert, but an older one can still be unknown.
        let line = request_in(op, &read_header(&self.work.join(rel_path)))
            .filter(|id| Some(id.as_str()) != own_id);
        if let Some(id) = line {
            let other = self.records.iter().find(|other| other.id == id);
            // A line is written before the call, so it proves nothing about a
            // record that Google refused or that was never sent.
            let left_nothing = other.is_some_and(|other| {
                other.google_task_id.is_empty()
                    && !needs_check(other)
                    && other.status != OutboxStatus::Synced
            });
            if let Some(other) = other.filter(|other| other.status == OutboxStatus::Syncing) {
                return Some(no_result_yet(other, rel_path));
            }
            if !left_nothing {
                let (app, field) = target(op);
                let item = match other.map(|other| other.google_task_id.as_str()) {
                    Some(found) if !found.is_empty() => format!("write its ID {found}"),
                    _ => format!("look for it in {app} and write its ID"),
                };
                return Some(format!(
                    "insert_waits: {rel_path} has the line \"{key}: {id}\", so Google may already have this item and nothing was sent. If it does, {item} into the note as {field}. If that line belongs to another note, delete it here. The next sync then tries again",
                    key = request_key(op),
                ));
            }
        }
        self.records
            .iter()
            .find(|other| {
                other.op == op
                    && Some(other.id.as_str()) != own_id
                    && unresolved_insert(other)
                    && may_be_same_note(&other.task_path, rel_path)
                    && self.carriers(other).is_empty()
            })
            .map(|other| {
                if other.status == OutboxStatus::Syncing {
                    return no_result_yet(other, rel_path);
                }
                format!(
                    "insert_waits: Google may already have an item for {path}, and no note has the line \"{key}: {id}\" of that request, so nothing was sent. Settle the older record of {path} first, or add that line to the note it belongs to; the next sync then tries again",
                    path = other.task_path,
                    key = request_key(op),
                    id = other.id,
                )
            })
    }

    /// The person has written an ID into the note of an unknown insert. Without
    /// a line, every note it may be must have an ID, so that ending the wait can
    /// never let another insert through.
    fn answered(&self, record: &OutboxRecord) -> bool {
        let linked = |header: &JsonValue| link_in(record.op, header).is_some();
        let carriers = self.carriers(record);
        if !carriers.is_empty() {
            return carriers.iter().any(|(_, header)| linked(header));
        }
        let mut candidates = self
            .notes()
            .headers
            .iter()
            .filter(|(rel, _)| may_be_same_note(&record.task_path, rel))
            .peekable();
        self.notes().complete
            && candidates.peek().is_some()
            && candidates.all(|(_, header)| linked(header))
    }

    /// An unknown insert whose note has the ID now: a drain settles it without
    /// a call.
    pub(super) fn settled_by_note(&self, record: &OutboxRecord) -> bool {
        insert_unconfirmed(record) && self.answered(record)
    }

    /// The same for a held row, which has no next try to wait for.
    pub(super) fn released(&self, record: &OutboxRecord) -> bool {
        record.status == OutboxStatus::AuthBlocked && self.settled_by_note(record)
    }

    /// The note of this request is no longer at its recorded path.
    pub(crate) fn carried_by_another(&self, record: &OutboxRecord) -> bool {
        if !unresolved_insert(record) {
            return false;
        }
        let carriers = self.carriers(record);
        !carriers.is_empty() && carriers.iter().all(|(rel, _)| *rel != record.task_path)
    }
}

pub(super) enum Gate {
    Send,
    /// Nothing is left to send.
    Settle,
    /// No call; the text names the reason and the next step.
    Hold(String),
}

/// Every record of the outbox, or the file that cannot be read. A listing that
/// skips files cannot establish that no earlier insert exists.
fn all_records(work: &Path) -> Result<Vec<OutboxRecord>, String> {
    let waits = |file: &str, err: String| {
        format!("insert_waits: Maru cannot read the outbox record {file} ({err}), which may be an insert of the same note, so nothing was sent. Look for its item in Google, then repair or remove that file; the next sync then tries again")
    };
    let dir = outbox_dir_for(work);
    let list_failed = |err: std::io::Error| waits(&dir.to_string_lossy(), err.to_string());
    let mut records = Vec::new();
    for entry in fs::read_dir(&dir).map_err(list_failed)? {
        let path = entry.map_err(list_failed)?.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let record = fs::read_to_string(&path)
            .map_err(|err| err.to_string())
            .and_then(|raw| {
                serde_json::from_str::<OutboxRecord>(&raw).map_err(|err| err.to_string())
            })
            .map_err(|err| waits(&path.to_string_lossy(), err))?;
        records.push(record);
    }
    Ok(records)
}

/// Decide one record. Call it under the workspace lock, right before the claim.
/// An insert whose note got an ID from another record becomes an update of it.
pub(super) fn check(work: &Path, record: &mut OutboxRecord) -> Gate {
    if !record.op.creates_remote() {
        return Gate::Send;
    }
    if insert_unconfirmed(record) {
        return if InsertGuard::new(work, std::slice::from_ref(record)).answered(record) {
            Gate::Settle
        } else {
            Gate::Hold(record.last_error.clone().unwrap_or_default())
        };
    }
    if !record.google_task_id.is_empty() {
        return Gate::Send;
    }
    if let Some(link) = link_in(record.op, &read_header(&work.join(&record.task_path))) {
        record.google_task_id = link.id;
        if link.container.is_some() {
            if record.op.is_calendar() {
                record.calendar_id = link.container;
            } else {
                record.google_task_list_id = link.container;
            }
        }
        return Gate::Send;
    }
    let records = match all_records(work) {
        Ok(records) => records,
        Err(reason) => return Gate::Hold(reason),
    };
    match InsertGuard::new(work, &records).blocker(record.op, &record.task_path, Some(&record.id)) {
        Some(reason) => Gate::Hold(reason),
        None => Gate::Send,
    }
}

/// Write the line of an insert into its note, before the call. The error is the
/// reason to hold the record.
pub(super) fn mark_note(
    workspace: &AtaskWorkspaceLock,
    work: &Path,
    record: &OutboxRecord,
) -> Result<(), String> {
    let path = work.join(&record.task_path);
    let write = || -> Result<(), String> {
        let raw = fs::read_to_string(&path).map_err(|err| err.to_string())?;
        let marked = update_frontmatter_content(
            &raw,
            request_key(record.op),
            Some(FrontmatterValue::String(record.id.clone())),
        )?;
        // A malformed header takes the line and still cannot be read.
        if request_in(record.op, &header_of(&marked)).as_deref() != Some(record.id.as_str()) {
            return Err("its header is not valid YAML".into());
        }
        if marked == raw {
            return Ok(());
        }
        workspace.replace(&path, &raw, &marked)
    };
    write().map_err(|err| {
        format!(
            "insert_note_unwritable: Maru cannot write this request into {} ({err}), so nothing was sent. Restore the note, its header or its permissions; the next sync then tries again",
            record.task_path
        )
    })
}

/// The note without the line of this record. The line of another record stays.
pub(crate) fn without_request(raw: &str, record: &OutboxRecord) -> Result<String, String> {
    if request_in(record.op, &header_of(raw)).as_deref() != Some(record.id.as_str()) {
        return Ok(raw.to_string());
    }
    update_frontmatter_content(raw, request_key(record.op), None)
}

const LINE_KEPT: &str = "Maru cannot remove the line";

/// Google's answer first, then why the line of the refused insert stayed.
pub(super) fn with_kept_line(answer: String, unmarked: &Result<(), String>) -> String {
    match unmarked {
        Ok(()) => answer,
        Err(err) => format!("{answer}\n{err}"),
    }
}

/// The part of a stored error that Google or gws wrote. The other part names a
/// path, which the text rules must not read.
pub(super) fn answer_in(error: &str) -> &str {
    error
        .find(&format!("\n{LINE_KEPT}"))
        .map_or(error, |at| &error[..at])
}

fn unmark_note(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    rel_path: &str,
    record: &OutboxRecord,
) -> Result<(), String> {
    let path = work.join(rel_path);
    let write = || -> Result<(), String> {
        lease.ensure_covered([path.clone()])?;
        let raw = fs::read_to_string(&path).map_err(|err| err.to_string())?;
        let updated = without_request(&raw, record)?;
        if updated == raw {
            return Ok(());
        }
        workspace.replace(&path, &raw, &updated)
    };
    write().map_err(|err| {
        format!(
            "{LINE_KEPT} \"{}: {}\" from {rel_path} ({err}). Check the permissions of the note or remove the line yourself; the next sync then tries again",
            request_key(record.op),
            record.id,
        )
    })
}

/// Remove the line after Google refused the insert, also from a note that moved
/// within the folders the guard reads.
pub(super) fn unmark_refused(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
) -> Result<(), String> {
    let guard = InsertGuard::new(work, std::slice::from_ref(record));
    let carriers = guard.carriers(record);
    if !carriers.iter().any(|(rel, _)| *rel == record.task_path) {
        // The line was written before the call. While the note that has it cannot
        // be read, its record is the only proof that nothing was created. A copy
        // does not stand in for that note.
        let unread = &guard.notes().unread;
        let own = unread.iter().find(|(rel, _)| *rel == record.task_path);
        if let Some((rel, err)) = own.or(unread.first()) {
            return Err(format!(
                "{LINE_KEPT} \"{}: {}\", because it cannot read {rel} ({err}). Restore that file or its permissions; the next sync then tries again",
                request_key(record.op),
                record.id,
            ));
        }
    }
    carriers
        .into_iter()
        .try_for_each(|(rel, _)| unmark_note(workspace, lease, work, rel, record))
}

/// Remove the line from the notes the guard reads that have its ID now. A copy
/// without an ID keeps it: whether that copy is another item is for the person
/// to say.
pub(super) fn unmark_answered(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
) -> Result<(), String> {
    let guard = InsertGuard::new(work, std::slice::from_ref(record));
    guard
        .carriers(record)
        .into_iter()
        .filter(|(_, header)| link_in(record.op, header).is_some())
        .try_for_each(|(rel, _)| unmark_note(workspace, lease, work, rel, record))
}

/// The note of a new item is no longer at its recorded path, and the note there
/// now is another item. True when the moved note already has the ID.
pub(super) fn settle_moved(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
) -> Result<bool, String> {
    let header = read_header(&work.join(&record.task_path));
    let line = request_in(record.op, &header);
    if link_in(record.op, &header).is_some() || line.as_ref() == Some(&record.id) {
        return Ok(false);
    }
    let (app, field) = target(record.op);
    let guard = InsertGuard::new(work, std::slice::from_ref(record));
    if !guard.carried_by_another(record) {
        // With the line of another insert it is the note of that insert.
        return match line {
            None => Ok(false),
            Some(_) => Err(format!(
                "note_moved: {app} has this item as {id}, but {rel} now waits for another insert. Put the note of this item back at that path; the next sync then writes the ID into it",
                id = record.google_task_id,
                rel = record.task_path,
            )),
        };
    }
    let carriers = guard.carriers(record);
    if carriers.iter().any(|(_, header)| {
        link_in(record.op, header).is_some_and(|link| link.id == record.google_task_id)
    }) {
        unmark_answered(workspace, lease, work, record)?;
        return Ok(true);
    }
    Err(format!(
        "note_moved: {app} has this item as {id}, but its note is now {rel}. Write {id} into that note as {field}; the next sync then ends this request",
        id = record.google_task_id,
        rel = carriers[0].0,
    ))
}

/// Google no longer has the item an update names. Take its ID out of the note
/// as well, or the note would answer for the insert that replaces it.
pub(super) fn forget_item(
    workspace: &AtaskWorkspaceLock,
    work: &Path,
    record: &OutboxRecord,
) -> Result<(), String> {
    if record.op.is_calendar() {
        return crate::calendar_sync::forget_event_id(workspace, work, record);
    }
    let path = work.join(&record.task_path);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("Cannot read {}: {err}", record.task_path)),
    };
    let named = link_in(record.op, &header_of(&raw)).map(|link| link.id);
    if named.as_deref() != Some(record.google_task_id.as_str()) {
        return Ok(());
    }
    let updated = update_frontmatter_content(&raw, "googleTaskId", None)?;
    workspace.replace(&path, &raw, &updated)
}
