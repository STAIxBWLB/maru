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

mod note_check;
pub(super) use note_check::Decision;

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
    if refused_by_google(&detail) || detail.contains("client error (Connect)") {
        InsertOutcome::NotCreated(detail)
    } else {
        InsertOutcome::Unknown(detail)
    }
}

/// Google's own code says that it did not carry out the request.
fn refused_by_google(detail: &str) -> bool {
    crate::gmail_gws::gws_error_code(detail)
        .is_some_and(|code| (400..500).contains(&code) && code != 408)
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

/// The list or calendar of a request, and the note field for it.
fn container_of(record: &OutboxRecord) -> (&Option<String>, &'static str) {
    if record.op.is_calendar() {
        (&record.calendar_id, "calendarId")
    } else {
        (&record.google_task_list_id, "googleTaskListId")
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
        && (record.last_error.as_deref().is_some_and(asks_for_check)
            || older_insert_may_exist(record))
}

fn asks_for_check(error: &str) -> bool {
    error.starts_with(PROVIDER_OUTCOME_UNKNOWN) || error.starts_with(PROVIDER_LOCAL_COMMIT_FAILED)
}

/// Why this row stays, with the next step. A row that an older version stored
/// has only the answer of Google.
pub(super) fn held_reason(record: &OutboxRecord) -> String {
    let error = record.last_error.as_deref().unwrap_or_default();
    if insert_unconfirmed(record) && !asks_for_check(error) {
        unknown_insert_text(record, error)
    } else {
        error.to_string()
    }
}

/// An insert that an older version stored without the mark for its result. It
/// was sent unless the row is as it was queued, and it may exist unless Google
/// refused it.
fn older_insert_may_exist(record: &OutboxRecord) -> bool {
    let as_queued = record.status == OutboxStatus::Ready
        && record.attempts == 0
        && record.last_error.is_none()
        && record.updated_at == record.created_at;
    record.op.creates_remote()
        && record.link_pending.is_none()
        && record.status != OutboxStatus::Prepared
        && !as_queued
        && !record.last_error.as_deref().is_some_and(refused_by_google)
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

/// `link_pending`, as it is stored from now on. A record of an older version
/// owes nothing when a note has its ID already; it may still have an update to
/// send. None while a note that cannot be read may be the one with the ID.
pub(super) fn owes_id(work: &Path, record: &OutboxRecord) -> Option<bool> {
    let owes = link_pending(record);
    if record.link_pending.is_some() || !owes {
        return Some(owes);
    }
    let guard = InsertGuard::new(work, std::slice::from_ref(record));
    let id = &record.google_task_id;
    if !guard.naming(record.op, id).is_empty() {
        return Some(false);
    }
    guard.sure_of_none(id, "").is_ok().then_some(true)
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

#[cfg(test)]
thread_local! {
    pub(super) static NOTE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The Google ID a note names, with the list or calendar it is in.
pub(super) struct Link {
    id: String,
    container: Option<String>,
}

fn header_of(raw: &str) -> JsonValue {
    crate::tasks::yaml_to_json(&parse_frontmatter(raw).meta)
}

/// The header of a note, empty without one. The error is why it cannot be read;
/// `header_of` gives an empty header for that too. A write into such a note
/// would put a second header before the first.
fn strict_header(raw: &str) -> Result<JsonValue, &'static str> {
    let text = raw.trim_start_matches('\u{feff}');
    if !text.starts_with("---") {
        return Ok(json!({}));
    }
    if text.len() != raw.len() {
        return Err("it starts with a byte order mark; save it as UTF-8 without one");
    }
    if text.starts_with("---\r\n") {
        return Err("it has CRLF line endings; save it with LF line endings");
    }
    crate::frontmatter::split_yaml(raw)
        .ok()
        .and_then(|(yaml, _)| crate::frontmatter::parse_yaml_mapping(yaml).ok())
        .map(|meta| crate::tasks::yaml_to_json(&meta))
        .ok_or("its header is not valid YAML")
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
        (
            field(&["googleTaskId", "google_task_id"]),
            field(&["googleTaskListId", "google_task_list_id"]),
        )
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

/// One reading of a note.
pub(super) struct Note {
    pub(super) rel: String,
    /// The text; for a file that is not UTF-8, what can be read of it.
    raw: String,
    /// Null when it cannot be read.
    header: JsonValue,
    /// Why the header cannot be read.
    fault: Option<String>,
    /// The text cannot be read either, so it may contain anything.
    opaque: bool,
    /// Only the task list reads the folder of this note, not the calendar scan.
    linked: bool,
}

impl Note {
    /// The only place that reads a note for the decision about a request, in the
    /// live folders and in the trash. None when there is no such file.
    fn read(path: &Path, rel: String) -> Option<Self> {
        let mut note = Self {
            rel,
            raw: String::new(),
            header: JsonValue::Null,
            fault: None,
            opaque: false,
            linked: false,
        };
        match fs::read(path).map(String::from_utf8) {
            Ok(Ok(raw)) => {
                match strict_header(&raw) {
                    Ok(header) => note.header = header,
                    Err(cause) => note.fault = Some(cause.into()),
                }
                note.raw = raw;
            }
            Ok(Err(err)) => {
                note.raw = String::from_utf8_lossy(err.as_bytes()).into_owned();
                note.fault = Some("it is not UTF-8".into());
                note.opaque = true;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
            Err(err) => {
                note.fault = Some(err.to_string());
                note.opaque = true;
            }
        }
        Some(note)
    }

    fn link(&self, op: OutboxOp) -> Option<Link> {
        link_in(op, &self.header)
    }
}

/// The notes of the live folders or of the trash.
#[derive(Default)]
struct Notes {
    all: Vec<Note>,
    /// Path and error of every folder that could not be listed.
    unlisted: Vec<(String, String)>,
}

impl Notes {
    /// Each file counts once, under the first name that leads to it.
    fn read(work: &Path, roots: impl IntoIterator<Item = (PathBuf, bool)>) -> Self {
        let mut notes = Self::default();
        let mut seen = std::collections::HashSet::new();
        let rel = |path: &Path| {
            let rel = path.strip_prefix(work).unwrap_or(path);
            rel.to_string_lossy().replace('\\', "/")
        };
        for (root, linked) in roots {
            if fs::symlink_metadata(&root).is_err() {
                continue;
            }
            for entry in walkdir::WalkDir::new(root) {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(err) => {
                        let path = err.path().map(rel).unwrap_or_default();
                        let cause = err.io_error().map(ToString::to_string);
                        let cause = cause.unwrap_or_else(|| err.to_string());
                        notes.unlisted.push((path, cause));
                        continue;
                    }
                };
                let path = entry.path();
                if entry.file_type().is_dir() || !crate::tasks::is_markdown(path) {
                    continue;
                }
                let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
                if !seen.insert(real) {
                    continue;
                }
                if let Some(note) = Note::read(path, rel(path)) {
                    notes.all.push(Note { linked, ..note });
                }
            }
        }
        notes
    }

    fn naming(&self, op: OutboxOp, id: &str) -> Vec<&Note> {
        let names = |note: &&Note| note.link(op).is_some_and(|link| link.id == id);
        self.all.iter().filter(names).collect()
    }

    /// Why Maru cannot say that no other note has this ID, line or title. `so` is
    /// what that means for the request.
    fn sure_of_none(&self, needle: &str, so: &str) -> Result<(), String> {
        let faulty = || self.all.iter().filter(|note| note.fault.is_some());
        let note = faulty()
            .find(|note| note.raw.contains(needle))
            .or_else(|| faulty().find(|note| note.opaque));
        let cause = |note: &'_ Note| note.fault.clone().unwrap_or_default();
        let hit = note.map(|note| (note.rel.clone(), cause(note)));
        hit.or_else(|| self.unlisted.first().cloned())
            .map_or(Ok(()), |(rel, cause)| {
                Err(format!("note_unreadable: Maru cannot read {rel} ({cause}). It may be the note with {needle}, so {so}. Repair that file or its permissions; the next sync then tries again"))
            })
    }
}

/// The outbox records next to the notes that carry them. The notes are read
/// once, and only when a record needs them.
pub(crate) struct InsertGuard<'a> {
    work: &'a Path,
    records: &'a [OutboxRecord],
    notes: OnceCell<Notes>,
    trash: OnceCell<Notes>,
}

impl<'a> InsertGuard<'a> {
    pub(crate) fn new(work: &'a Path, records: &'a [OutboxRecord]) -> Self {
        Self {
            work,
            records,
            notes: OnceCell::new(),
            trash: OnceCell::new(),
        }
    }

    fn notes(&self) -> &Notes {
        self.notes.get_or_init(|| {
            #[cfg(test)]
            NOTE_READS.with(|reads| reads.set(reads.get() + 1));
            // Every caller reads the same folders, also one that asks about a
            // single record.
            let stored = list_records(self.work).unwrap_or_default();
            let tasks = crate::maru_dir::configured_tasks_root(self.work);
            let tasks = tasks.as_deref().unwrap_or("tasks");
            let tasks = crate::tasks::resolve_tasks_root(self.work, tasks)
                .unwrap_or_else(|_| self.work.join("tasks"));
            // The task list follows a bucket that is a linked folder; the walk below
            // `tasks` does not. The names of the two scans come first, because the
            // requests have them.
            use crate::tasks::TaskBucket::{Active, Archive, Backlog, Calendar};
            let buckets = [Active, Backlog, Archive, Calendar];
            let buckets = buckets.map(|bucket| tasks.join(bucket.as_str()));
            let is_link = |path: &PathBuf| path.is_symlink() && path.is_dir();
            let linked = buckets.into_iter().filter(is_link).map(|path| (path, true));
            let scanned = [self.work.join("tasks"), self.work.join("calendar"), tasks];
            let recorded: std::collections::BTreeSet<_> = self
                .records
                .iter()
                .chain(&stored)
                .filter_map(|record| record.task_path.split('/').next())
                .filter(|root| !root.is_empty())
                .collect();
            let recorded = recorded.into_iter().map(|root| self.work.join(root));
            let own = scanned
                .into_iter()
                .chain(recorded)
                .map(|path| (path, false));
            Notes::read(self.work, linked.chain(own))
        })
    }

    /// The deleted task notes. They decide only when no live note has the ID.
    fn trash(&self) -> &Notes {
        let root = self.work.join(".maru/trash/tasks");
        self.trash
            .get_or_init(|| Notes::read(self.work, [(root, false)]))
    }

    /// The notes with the line of this record.
    fn carriers(&self, record: &OutboxRecord) -> Vec<&Note> {
        self.notes()
            .all
            .iter()
            .filter(|note| {
                request_in(record.op, &note.header).as_deref() == Some(record.id.as_str())
            })
            .collect()
    }

    /// Every note that an open record names by its line or its ID, or that answers
    /// an unknown insert.
    pub(super) fn own_notes(&self) -> Vec<&str> {
        let open = |record: &&OutboxRecord| record.status != OutboxStatus::Synced;
        self.records
            .iter()
            .filter(open)
            .flat_map(|record| {
                let carriers = self.carriers(record);
                let mut rels: Vec<_> = carriers.iter().map(|note| note.rel.as_str()).collect();
                if !record.google_task_id.is_empty() {
                    rels.extend(self.naming(record.op, &record.google_task_id));
                } else if insert_unconfirmed(record) {
                    rels.extend(self.answers(record).into_iter().map(|(rel, _)| rel));
                }
                rels
            })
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
        !self.answers(record).is_empty()
    }

    /// The notes that answer an unknown insert, with the ID each one names.
    fn answers<'b>(&'b self, record: &OutboxRecord) -> Vec<(&'b str, Link)> {
        let linked = |note: &'b Note| note.link(record.op).map(|link| (note.rel.as_str(), link));
        let carriers = self.carriers(record);
        if !carriers.is_empty() {
            return carriers.into_iter().filter_map(linked).collect();
        }
        if !self.notes().unlisted.is_empty() {
            return Vec::new();
        }
        self.notes()
            .all
            .iter()
            .filter(|note| may_be_same_note(&record.task_path, &note.rel))
            .map(linked)
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    /// Google has the item, and a note ends this record without a call.
    pub(super) fn needs_no_call(&self, record: &OutboxRecord) -> bool {
        unresolved_insert(record)
            && matches!(self.decide(record), Decision::Settle | Decision::WriteBack)
    }

    /// The same for a held row, which has no next try to wait for.
    pub(super) fn released(&self, record: &OutboxRecord) -> bool {
        record.status == OutboxStatus::AuthBlocked && self.needs_no_call(record)
    }

    /// The note of this request is no longer at its recorded path.
    pub(crate) fn carried_by_another(&self, record: &OutboxRecord) -> bool {
        if !unresolved_insert(record) {
            return false;
        }
        let carriers = self.carriers(record);
        !carriers.is_empty() && carriers.iter().all(|note| note.rel != record.task_path)
    }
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
/// ponytail: each row reads the notes again; share one reading per run if large
/// workspaces make a sync slow.
pub(super) fn decide(work: &Path, record: &OutboxRecord) -> Decision {
    let records = list_records(work).unwrap_or_default();
    InsertGuard::new(work, &records).decide(record)
}

/// Every write into a note goes through here, so that a conflict names what to do
/// next for this kind of request.
pub(crate) fn replace_note(
    workspace: &AtaskWorkspaceLock,
    work: &Path,
    op: OutboxOp,
    rel_path: &str,
    raw: &str,
    updated: &str,
) -> Result<(), String> {
    if let (Ok(_), Err(cause)) = (strict_header(raw), strict_header(updated)) {
        return Err(format!("Maru cannot change the header of {rel_path} without damage ({cause}). Write the header with one \"key: value\" on each line"));
    }
    let written = workspace.replace(&work.join(rel_path), raw, updated);
    written.map_err(|err| {
        if op.is_calendar() {
            crate::calendar_sync::name_note(err, rel_path)
        } else {
            err
        }
    })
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
        if let Some(link) = link_in(record.op, &strict_header(&raw)?) {
            return Err(format!("it has the ID {} by now", link.id));
        }
        let marked = with_request(&raw, record)?;
        if marked == raw {
            return Ok(());
        }
        replace_note(workspace, work, record.op, &record.task_path, &raw, &marked)
    };
    write().map_err(|err| {
        format!(
            "insert_note_unwritable: Maru cannot write this request into {} ({err}), so nothing was sent. Restore the note, its header or its permissions; the next sync then tries again",
            record.task_path
        )
    })
}

/// The note with the line of this record, which must be readable there: only the
/// line binds the request to its note.
fn with_request(raw: &str, record: &OutboxRecord) -> Result<String, String> {
    let key = request_key(record.op);
    let line = FrontmatterValue::String(record.id.clone());
    let marked = update_frontmatter_content(raw, key, Some(line))?;
    let read = strict_header(&marked).map(|header| request_in(record.op, &header));
    match read {
        Ok(Some(id)) if id == record.id => Ok(marked),
        read => Err(format!(
            "the header cannot take the line \"{key}: {}\" ({}). Write the header with one \"key: value\" on each line",
            record.id,
            read.err().unwrap_or("Maru cannot read the line back"),
        )),
    }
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

/// Why this record is held now. While the line of a refused insert may still be
/// in a note, the answer of Google stays in front of the newest reason.
pub(super) fn held_text(work: &Path, record: &OutboxRecord, reason: String) -> String {
    let stored = record.last_error.as_deref().unwrap_or_default();
    let answer = answer_in(stored);
    let guard = InsertGuard::new(work, std::slice::from_ref(record));
    if answer.len() == stored.len()
        || guard.carriers(record).is_empty() && guard.sure_of_none(&record.id, "").is_ok()
    {
        return reason;
    }
    let reason = reason.trim_start_matches("note_unreadable: ");
    let key = request_key(record.op);
    format!("{answer}\n{LINE_KEPT} \"{key}: {}\". {reason}", record.id)
}

fn unmark_note(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    rel_path: &str,
    record: &OutboxRecord,
    only_linked: bool,
) -> Result<(), String> {
    let path = work.join(rel_path);
    let write = || -> Result<(), String> {
        lease.ensure_covered([path.clone()])?;
        let raw = fs::read_to_string(&path).map_err(|err| err.to_string())?;
        let updated = without_request(&raw, record)?;
        if updated == raw || only_linked && link_of(record.op, &raw).0.is_none() {
            return Ok(());
        }
        replace_note(workspace, work, record.op, rel_path, &raw, &updated)
    };
    write().map_err(|err| line_kept(record, rel_path, &err))
}

fn line_kept(record: &OutboxRecord, rel_path: &str, err: &str) -> String {
    format!(
        "{LINE_KEPT} \"{}: {}\" from {rel_path} ({err}). Check the permissions of the note or remove the line yourself; the next sync then tries again",
        request_key(record.op),
        record.id,
    )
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
    // While a note that may have the line cannot be read, its record is the only
    // proof that nothing was created. A copy does not stand in for that note.
    let kept = "the line may still be there and Maru keeps this request";
    guard.sure_of_none(&record.id, kept).map_err(|reason| {
        let key = request_key(record.op);
        let reason = reason.trim_start_matches("note_unreadable: ");
        format!("{LINE_KEPT} \"{key}: {}\". {reason}", record.id)
    })?;
    carriers
        .into_iter()
        .try_for_each(|note| unmark_note(workspace, lease, work, &note.rel, record, false))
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
        .filter(|note| note.link(record.op).is_some())
        .try_for_each(|note| unmark_note(workspace, lease, work, &note.rel, record, true))
}

/// The person wrote only the ID into the note of an unknown insert. The item is
/// in the list or calendar of the record, not in the default one.
fn keep_container(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
) -> Result<(), String> {
    let (container, key) = container_of(record);
    let Some(container) = container else {
        return Ok(());
    };
    let guard = InsertGuard::new(work, std::slice::from_ref(record));
    let answers = guard.answers(record);
    let open: Vec<&str> = answers
        .iter()
        .filter(|(_, link)| link.container.is_none())
        .map(|(rel, _)| *rel)
        .collect();
    let named = answers
        .iter()
        .any(|(_, link)| link.container.as_ref() == Some(container));
    if named {
        return Ok(());
    }
    if answers.len() > 1 {
        return Err(format!(
            "{} may be the note of this request, and its item is in {container}. Write \"{key}: {container}\" into the note that has the ID of that item; the next sync then ends the request",
            answers.iter().map(|(rel, _)| *rel).collect::<Vec<_>>().join(" or "),
        ));
    }
    let Some(rel) = open.first().copied() else {
        return Ok(());
    };
    let so = format!("\"{key}: {container}\" is not in the note yet");
    guard.sure_of_none(&record.id, &so)?;
    let path = work.join(rel);
    lease.ensure_covered([path.clone()])?;
    let raw = fs::read_to_string(&path).map_err(|err| format!("Cannot read {rel}: {err}"))?;
    let unmarked = without_request(&raw, record)?;
    let updated = update_frontmatter_content(
        &unmarked,
        key,
        Some(FrontmatterValue::String(container.clone())),
    )?;
    replace_note(workspace, work, record.op, rel, &raw, &updated).map_err(|err| {
        if unmarked != raw {
            return line_kept(record, rel, &err);
        }
        format!(
            "Maru cannot write \"{key}: {container}\" into {rel} ({err}). Check the permissions of the note or write the line yourself; the next sync then tries again"
        )
    })
}

/// The ID and the list or calendar that a note names.
pub(super) fn link_of(op: OutboxOp, raw: &str) -> (Option<String>, Option<String>) {
    match link_in(op, &header_of(raw)) {
        Some(link) => (Some(link.id), link.container),
        None => (None, None),
    }
}

/// The note that gets what `call` brought. None when it names no item any more
/// and the record owes it nothing.
pub(super) fn note_to_link(work: &Path, call: &OutboxRecord) -> Result<Option<String>, String> {
    let guard = InsertGuard::new(work, std::slice::from_ref(call));
    let naming = guard.naming(call.op, &call.google_task_id);
    let recorded = naming.iter().find(|rel| **rel == call.task_path);
    if let Some(rel) = recorded.or(naming.first()) {
        return Ok(Some(rel.to_string()));
    }
    if call.link_pending != Some(true) {
        return Ok(None);
    }
    guard.note_with_line(call).map(Some)
}

/// False when the note of this call has moved, so that what is at its old path
/// says nothing about it.
pub(super) fn note_stayed(work: &Path, call: &OutboxRecord) -> bool {
    let guard = InsertGuard::new(work, std::slice::from_ref(call));
    let rels: Vec<&str> = if call.google_task_id.is_empty() {
        let carriers = guard.carriers(call);
        carriers.iter().map(|note| note.rel.as_str()).collect()
    } else {
        guard.naming(call.op, &call.google_task_id)
    };
    rels.is_empty() || rels.contains(&call.task_path.as_str())
}

/// Google has no item for this insert, or no longer has the one it replaces, so
/// its line says nothing once the record ends.
fn made_nothing(work: &Path, record: &OutboxRecord) -> bool {
    let guard = InsertGuard::new(work, std::slice::from_ref(record));
    record.op.creates_remote()
        && !insert_unconfirmed(record)
        && (record.google_task_id.is_empty()
            || guard.naming(record.op, &record.google_task_id).is_empty())
}

/// End a record that needs no call: write an ID that a note still lacks, and
/// remove the line from the notes that have theirs.
pub(super) fn finish_without_call(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    record: &mut OutboxRecord,
) -> Result<(), String> {
    if !link_pending(record) {
        let kept = if insert_unconfirmed(record) {
            keep_container(workspace, lease, work, record)
        } else {
            Ok(())
        };
        let ended = kept.and_then(|()| {
            if made_nothing(work, record) {
                unmark_refused(workspace, lease, work, record)
            } else {
                unmark_answered(workspace, lease, work, record)
            }
        });
        return ended.map_err(|reason| {
            if insert_unconfirmed(record) {
                // Still an unknown insert, so nothing can send it again.
                unknown_insert_text(record, &reason)
            } else {
                reason
            }
        });
    }
    let mut call = record.clone();
    write_back_provider_ids(workspace, lease, work, &mut call)
        .map_err(|err| format!("write_back_failed: {err}"))?;
    // Stored before the ledger, or a failure there would write an ID again that
    // a person has removed since.
    record.link_pending = Some(false);
    write_record_in_transaction(lease, work, record)?;
    // What Google got is not known here, so the next scan sends the event once.
    call.calendar = call.calendar.map(|_| CalendarPayload {
        summary: String::new(),
        start_iso: String::new(),
        end_iso: String::new(),
        time_zone: String::new(),
    });
    crate::calendar_sync::remember_event(work, &call)
        .map_err(|err| format!("write_back_failed: {err}"))
}

/// The link of this text to the item of the call. None when it names another
/// item by now, or the same ID in another list or calendar. Every removal of a
/// link asks this about the text that it replaces.
pub(super) fn link_to_item(
    work: &Path,
    call: &OutboxRecord,
    raw: &str,
) -> Result<Option<Link>, String> {
    let Some(link) = link_in(call.op, &header_of(raw)) else {
        return Ok(None);
    };
    let own = container_of(call).0.as_deref();
    let same = match link.container.as_deref() {
        None => true,
        Some(named) if own == Some(named) => true,
        Some(named) if call.op.is_calendar() => {
            own == crate::calendar_sync::calendar_named(work, named)?.as_deref()
        }
        Some(_) => false,
    };
    Ok((same && link.id == call.google_task_id).then_some(link))
}

/// The event is gone. Every note that names it loses its ID, wherever that note
/// is now. A note that names another calendar by now has another event.
pub(super) fn settle_deleted_event(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    call: &OutboxRecord,
) -> Result<(), String> {
    let guard = InsertGuard::new(work, std::slice::from_ref(call));
    for rel in guard.naming(call.op, &call.google_task_id) {
        let raw = fs::read_to_string(work.join(rel))
            .map_err(|err| format!("Cannot read {rel}: {err}"))?;
        if link_to_item(work, call, &raw)?.is_none() {
            continue;
        }
        lease.ensure_covered([work.join(rel)])?;
        crate::calendar_sync::forget_event(workspace, work, rel, &raw)?;
    }
    crate::calendar_sync::forget_ledger_event(work, &call.google_task_id)
}

/// Google no longer has the item an update names. Its note takes the line of the
/// insert that replaces it and loses the ID in one write. False when no note
/// names the ID any more, or when the note names another list or calendar than
/// the one Google answered for: the next try goes there.
pub(super) fn forget_item(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    call: &OutboxRecord,
) -> Result<bool, String> {
    let guard = InsertGuard::new(work, std::slice::from_ref(call));
    let naming = guard.naming(call.op, &call.google_task_id);
    let recorded = naming.iter().find(|rel| **rel == call.task_path);
    let Some(rel) = recorded.or(naming.first()) else {
        return Ok(false);
    };
    let path = work.join(rel);
    lease.ensure_covered([path.clone()])?;
    let raw = fs::read_to_string(&path)
        .map_err(|err| format!("write_back_failed: Cannot read {rel}: {err}"))?;
    let (app, field) = target(call.op);
    let (_, container) = container_of(call);
    let keys: &[&str] = if call.op.is_calendar() {
        &["calendarEventId", "calendar_event_id"]
    } else {
        &["googleTaskId", "google_task_id"]
    };
    let Some(link) = link_to_item(work, call, &raw)? else {
        return Ok(false);
    };
    if link.container.is_none() {
        return Err(format!(
            "item_not_found: {app} does not have {id} where Maru looked, and {rel} has no {container}, so the item may be somewhere else and was not created again. Write its {container} into the note, or remove {field} from it if the item is gone; the next sync then tries again",
            id = call.google_task_id,
        ));
    }
    let mut updated = with_request(&raw, call).map_err(|err| {
        format!(
            "write_back_failed: Maru cannot change {rel}: {err}; the next sync then tries again"
        )
    })?;
    for key in keys {
        updated = update_frontmatter_content(&updated, key, None)?;
    }
    replace_note(workspace, work, call.op, rel, &raw, &updated)
        .map_err(|err| format!("write_back_failed: {err}"))?;
    if call.op.is_calendar() {
        crate::calendar_sync::forget_ledger_event(work, &call.google_task_id)
            .map_err(|err| format!("write_back_failed: {err}"))?;
    }
    Ok(true)
}
