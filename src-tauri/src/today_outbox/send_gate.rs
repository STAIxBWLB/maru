//! The check between a queued insert and Google (#788).
//!
//! Before an insert is sent, its record ID goes into the note as one line. The
//! line moves with the note, so the note itself says that Google may already
//! have its item. A known result removes the line; an unknown one keeps it, and
//! only an ID written into the note ends the wait. Ask here and never at a call
//! site: the rule broke each time a place had its own check.

use super::*;
use crate::document::{revision_for, write_version_snapshot_in_transaction};
use crate::vault_guard::{managed_note, validate_managed_write};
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
    /// gws did not start because this one request is too large for the system.
    pub too_large: bool,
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
            too_large: too_large(&err),
            text: format!("gws_spawn_failed: {err}"),
        })?;
    collect(child)
}

/// Windows reports a command line that is too long as `ERROR_FILENAME_EXCED_RANGE`.
pub(super) fn too_large(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::ArgumentListTooLong
        || cfg!(windows) && err.raw_os_error() == Some(206)
}

pub(super) fn collect(child: Child) -> Result<Output, CallError> {
    child.wait_with_output().map_err(|err| CallError {
        started: true,
        too_large: false,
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
    format!("{detail}\n{ended} ({}). {GWS_SILENT_HINT}", output.status)
        .trim_start()
        .to_string()
}

/// The app that holds the item, and the note field for its ID.
pub(super) fn target(op: OutboxOp) -> (&'static str, &'static str) {
    if op.is_calendar() {
        ("Google Calendar", "calendarEventId")
    } else {
        ("Google Tasks", "googleTaskId")
    }
}

/// Where a request that names this list or calendar goes. A task request without a
/// list goes to the default one.
fn sent_to(op: OutboxOp, container: Option<&str>) -> Option<&str> {
    container.or((!op.is_calendar()).then_some(DEFAULT_TASK_LIST))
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
pub(super) fn request_key(op: OutboxOp) -> &'static str {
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
        "{PROVIDER_OUTCOME_UNKNOWN} Google may have created this item. Look for it in {app}, and create it there if it is missing. Then write its ID as {field} into the note with the line \"{key}: {id}\" (add that line if no note has it) and choose Today > Sync status > Refresh all; Maru does not send this insert again",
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
    if !insert_unconfirmed(record) {
        return error.to_string();
    }
    let error = &error[..error.len() - note_detail(error).len()];
    if asks_for_check(error) {
        // The step that versions up to 1.1.40 stored. Not every sync sends a task.
        let step = ") and choose Today > Sync status > Refresh all; Maru";
        error.replacen(") and sync again; Maru", step, 1)
    } else {
        unknown_insert_text(record, error)
    }
}

/// The same, with what the last run found in the notes.
pub(super) fn shown_reason(record: &OutboxRecord) -> String {
    let stored = record.last_error.as_deref().unwrap_or_default();
    format!("{}{}", held_reason(record), note_detail(stored))
}

/// The part of the text of an unknown insert that says what stands in the way of
/// its note. Every run finds it again.
fn note_detail(error: &str) -> &str {
    let starts = ["\nnote_", "\ninsert_waits"].map(|lead| error.find(lead));
    let first = starts.into_iter().flatten().min();
    first.map_or("", |at| &error[at..])
}

/// An insert that an older version stored without the mark for its result. It
/// was sent unless the row is as it was queued, and it may exist unless Google
/// refused it, or the version stored `UPSERT_RECREATING` before it sent it. That
/// version kept the error of the last try while it sent the next one, so the
/// error says nothing about a row that was cut off: `Syncing`, or `Ready` after
/// the recovery.
fn older_insert_may_exist(record: &OutboxRecord) -> bool {
    let as_queued = record.status == OutboxStatus::Ready
        && record.attempts == 0
        && record.last_error.is_none()
        && record.updated_at == record.created_at;
    let call_ended = matches!(
        record.status,
        OutboxStatus::RetryNeeded | OutboxStatus::AuthBlocked
    );
    let was_not_made =
        |error: &str| error.starts_with(UPSERT_RECREATING) || refused_by_google(error);
    record.op.creates_remote()
        && record.link_pending.is_none()
        && record.status != OutboxStatus::Prepared
        && !as_queued
        && !(call_ended && record.last_error.as_deref().is_some_and(was_not_made))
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
/// send. None while that may be a copy, because another note, also a deleted one,
/// has the line of the request or may have it, or while a note without a match
/// cannot be read.
pub(super) fn owes_id(guard: &InsertGuard, record: &OutboxRecord) -> Option<bool> {
    let owes = link_pending(record);
    if record.link_pending.is_some() || !owes {
        return Some(owes);
    }
    if !guard.with_id(record).ok()?.is_empty() {
        // The same question holds the record below, so its old error stays with it.
        return guard.carrier(record, "").is_ok().then_some(false);
    }
    let unread = guard.sure_of_none(&record.google_task_id, "");
    unread.is_ok().then_some(true)
}

/// Google may hold an item for this record that no note names yet.
fn unresolved_insert(record: &OutboxRecord) -> bool {
    record.op.creates_remote()
        && record.status != OutboxStatus::Synced
        && (insert_unconfirmed(record) || link_pending(record))
}

/// Where the note of this record was: when it was queued, and when it was sent.
pub(super) fn recorded_paths(record: &OutboxRecord) -> impl Iterator<Item = &str> {
    let sent_from = record.sent_from.as_deref();
    std::iter::once(record.task_path.as_str()).chain(sent_from)
}

/// The note of this record is at `rel_path`, or may be.
fn may_be_its_note(record: &OutboxRecord, rel_path: &str) -> bool {
    recorded_paths(record).any(|recorded| may_be_same_note(recorded, rel_path))
}

/// `rel_path` is the note at `recorded`, or may be that note after bucket moves,
/// which keep the file name or add a number each time. Only for a record that no
/// note names, as older versions left them. Too wide on purpose: a match only
/// holds an insert back.
pub(crate) fn may_be_same_note(recorded: &str, rel_path: &str) -> bool {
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
    pub(super) static OUTBOX_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
fn strict_header(raw: &str) -> Result<JsonValue, String> {
    if let Some((_, cause)) = crate::frontmatter::unread_header(raw) {
        return Err(cause);
    }
    if !raw.trim_start_matches('\u{feff}').starts_with("---") {
        return Ok(json!({}));
    }
    let invalid = "its header is not valid YAML";
    let (yaml, _) = crate::frontmatter::split_yaml(raw).map_err(|cause| {
        match cause {
            "frontmatter_unclosed" => "no line ends its header; put a line with only \"---\" below its last property and save it",
            _ => "its first line starts with \"---\" but opens no header; put only \"---\" on that line if a header follows, or an empty line above it if none does, and save it",
        }
        .to_string()
    })?;
    let meta = crate::frontmatter::parse_yaml_mapping(yaml).map_err(|_| invalid)?;
    if crate::frontmatter::repeats_google_id(yaml) {
        return Err("its header has the same Google ID, list or calendar property twice; keep one of the two lines".into());
    }
    Ok(crate::tasks::yaml_to_json(&meta))
}

fn request_in(op: OutboxOp, header: &JsonValue) -> Option<String> {
    crate::tasks::string_field(header, request_key(op))
}

fn link_in(op: OutboxOp, header: &JsonValue) -> Option<Link> {
    let field = |keys: [&str; 2]| {
        keys.iter()
            .find_map(|key| crate::tasks::string_field(header, key))
    };
    let [id, container] = link_keys(op).map(field);
    Some(Link { id: id?, container })
}

/// This header gives the ID, in either spelling.
fn names_id(op: OutboxOp, header: &JsonValue, id: &str) -> bool {
    let [keys, _] = link_keys(op);
    let value = |key| crate::tasks::string_field(header, key);
    keys.into_iter()
        .any(|key| value(key).as_deref() == Some(id))
}

/// An error when the two spellings of one property differ.
fn one_value(header: &JsonValue, [key, other]: [&str; 2]) -> Result<(), String> {
    let value = |key| crate::tasks::string_field(header, key);
    match (value(key), value(other)) {
        (Some(first), Some(second)) if first != second => Err(format!(
            "note_ambiguous: the note has \"{key}: {first}\" and \"{other}: {second}\", so Maru cannot say which one is right and changed nothing. Remove the wrong one; the next sync then tries again"
        )),
        _ => Ok(()),
    }
}

/// Why the link in the header of this note is unclear: the two spellings of its ID,
/// or of its list or calendar, differ.
pub(crate) fn link_conflict(op: OutboxOp, rel: &str, header: &JsonValue) -> Option<String> {
    let mut results = link_keys(op)
        .into_iter()
        .map(|keys| one_value(header, keys));
    results
        .find_map(Result::err)
        .map(|err| format!("{err} ({rel})"))
}

/// Both spellings of the ID, and of the list or calendar.
fn link_keys(op: OutboxOp) -> [[&'static str; 2]; 2] {
    if op.is_calendar() {
        [
            ["calendarEventId", "calendar_event_id"],
            ["calendarId", "calendar_id"],
        ]
    } else {
        [
            ["googleTaskId", "google_task_id"],
            ["googleTaskListId", "google_task_list_id"],
        ]
    }
}

/// Why a note waits for an insert that is still being sent. What to do about an
/// unknown result is said once there is one.
fn no_result_yet(other: &OutboxRecord, rel_path: &str) -> String {
    format!(
        "insert_waits: {rel_path} waits for the request \"{key}: {id}\" of {path}, which has no result yet, so nothing was sent. The next sync tries again",
        key = request_key(other.op),
        id = other.id,
        path = other.sent_from.as_deref().unwrap_or(&other.task_path),
    )
}

/// One reading of a note.
#[derive(Default)]
pub(super) struct Note {
    /// The first name of the file itself, or of a link to it when no folder that
    /// was read has the file.
    pub(super) rel: String,
    /// Its other names, which links in the workspace give it.
    also: Vec<String>,
    /// The names that are a link to the file. Tasks does not list these.
    links: Vec<String>,
    /// The first name under which the calendar scan reads it, which .maruignore
    /// does not exclude. A note without one gives no event.
    scanned_as: Option<String>,
    /// The text; for a file that is not UTF-8, what can be read of it.
    raw: String,
    /// Null when it cannot be read.
    header: JsonValue,
    /// Why the header cannot be read.
    fault: Option<String>,
    /// The text cannot be read either, so it may contain anything.
    opaque: bool,
}

impl Note {
    /// The only place that reads a note for the decision about a request, in the
    /// live folders and in the trash. None when there is no such file.
    fn read(path: &Path, rel: String) -> Option<Self> {
        let mut note = Self {
            rel,
            ..Self::default()
        };
        match fs::read(path).map(String::from_utf8) {
            Ok(Ok(raw)) => {
                match strict_header(&raw) {
                    Ok(header) => note.header = header,
                    Err(cause) => note.fault = Some(cause),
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

    fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.rel)
            .chain(&self.also)
            .map(String::as_str)
    }

    fn is_link(&self, name: &str) -> bool {
        self.links.iter().any(|link| link == name)
    }

    fn has_name(&self, rel: &str) -> bool {
        self.names().any(|name| name == rel)
    }

    /// The name under which a request of this kind knows the note.
    fn path_for(&self, op: OutboxOp) -> &str {
        let scanned = self.scanned_as.as_deref().filter(|_| op.is_calendar());
        scanned.unwrap_or(&self.rel)
    }

    fn has_line_of(&self, record: &OutboxRecord) -> bool {
        request_in(record.op, &self.header).as_deref() == Some(record.id.as_str())
    }
}

fn names_of(notes: &[&Note]) -> String {
    let names: Vec<_> = notes.iter().map(|note| note.rel.as_str()).collect();
    names.join(" and ")
}

/// An error when one of these notes gives two different IDs.
fn one_id_each(op: OutboxOp, notes: &[&Note]) -> Result<(), String> {
    let [keys, _] = link_keys(op);
    notes.iter().try_for_each(|note| {
        one_value(&note.header, keys).map_err(|err| format!("{err} ({})", note.rel))
    })
}

/// The list or calendar that this note names. An error when it names two.
fn named_container(op: OutboxOp, note: &Note) -> Result<Option<String>, String> {
    let [_, keys] = link_keys(op);
    one_value(&note.header, keys).map_err(|err| format!("{err} ({})", note.rel))?;
    let value = |key: &&str| crate::tasks::string_field(&note.header, key);
    Ok(keys.iter().find_map(value))
}

/// Whether the calendar scan reads each root. Another entry may name the same
/// folder without the scan. Each entry is looked up once.
pub(super) fn scanned_roots<T: Eq + std::hash::Hash>(roots: &[(T, bool)]) -> Vec<bool> {
    let scanned = roots.iter().filter(|(_, scan)| *scan);
    let scanned: std::collections::HashSet<_> = scanned.map(|(root, _)| root).collect();
    roots
        .iter()
        .map(|(root, _)| scanned.contains(root))
        .collect()
}

/// The notes of the live folders or of the trash.
#[derive(Default)]
struct Notes {
    all: Vec<Note>,
    /// Path and error of every folder that could not be listed.
    unlisted: Vec<(String, String)>,
}

impl Notes {
    /// Each file is read once and keeps every name that leads to it. The calendar
    /// scan reads the roots with `true`.
    fn read(work: &Path, roots: impl IntoIterator<Item = (PathBuf, bool)>) -> Self {
        let roots: Vec<_> = roots.into_iter().collect();
        let mut notes = Self::default();
        let mut seen = std::collections::HashMap::new();
        let mut walked = std::collections::HashSet::new();
        let ignored = crate::vault::load_maruignore(work);
        let seen_by_scan =
            |name: &str| !crate::vault::matches_maruignore(Path::new(name), &ignored);
        let rel = |path: &Path| {
            let rel = path.strip_prefix(work).unwrap_or(path);
            rel.to_string_lossy().replace('\\', "/")
        };
        // With the workspace itself as the tasks folder, a walk would take the
        // deleted notes for live ones.
        let own = work.join(".maru");
        // A linked bucket may lead to them too.
        let trash = own.join("trash");
        let deleted = trash.canonicalize().ok();
        for ((root, _), scanned) in roots.iter().zip(scanned_roots(&roots)) {
            let deleted = deleted.as_ref().filter(|_| !root.starts_with(&trash));
            if !walked.insert(root.clone()) {
                continue;
            }
            if let Err(err) = fs::symlink_metadata(root) {
                // Only a folder that is not there has no notes.
                use std::io::ErrorKind::{NotADirectory, NotFound};
                if !matches!(err.kind(), NotFound | NotADirectory) {
                    notes.unlisted.push((rel(root), err.to_string()));
                }
                continue;
            }
            let walk = walkdir::WalkDir::new(root).into_iter();
            for entry in walk.filter_entry(|entry| entry.path() != own) {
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
                if deleted.is_some_and(|deleted| real.starts_with(deleted)) {
                    continue;
                }
                let name = rel(path);
                let at = match seen.get(&real) {
                    Some(at) => *at,
                    None => {
                        let Some(note) = Note::read(path, name.clone()) else {
                            continue;
                        };
                        notes.all.push(note);
                        seen.insert(real, notes.all.len() - 1);
                        notes.all.len() - 1
                    }
                };
                let note = &mut notes.all[at];
                if scanned && entry.file_type().is_file() && seen_by_scan(&name) {
                    note.scanned_as.get_or_insert_with(|| name.clone());
                }
                if !entry.file_type().is_file() {
                    note.links.push(name.clone());
                }
                if !note.has_name(&name) {
                    note.also.push(name);
                    if note.links.contains(&note.rel) && entry.file_type().is_file() {
                        let own = note.also.len() - 1;
                        std::mem::swap(&mut note.rel, &mut note.also[own]);
                    }
                }
            }
        }
        notes
    }

    fn naming(&self, op: OutboxOp, id: &str) -> Vec<&Note> {
        let names = |note: &&Note| names_id(op, &note.header, id);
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
    /// Every stored record, or the file of the outbox that cannot be read.
    outbox: OnceCell<Result<Vec<OutboxRecord>, String>>,
}

impl<'a> InsertGuard<'a> {
    pub(crate) fn new(work: &'a Path, records: &'a [OutboxRecord]) -> Self {
        Self {
            work,
            records,
            notes: OnceCell::new(),
            trash: OnceCell::new(),
            outbox: OnceCell::new(),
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
            // `tasks` does not. Its names come first, because they have the bucket.
            use crate::tasks::TaskBucket::{Active, Archive, Backlog, Calendar};
            let buckets = [Active, Backlog, Archive, Calendar];
            let buckets = buckets.map(|bucket| tasks.join(bucket.as_str()));
            let is_link = |path: &PathBuf| path.is_symlink() && path.is_dir();
            let linked = buckets.into_iter().filter(is_link);
            // The folders of the open requests, and the note of each one in case a
            // link leads to it.
            let open: Vec<&str> = self
                .records
                .iter()
                .chain(&stored)
                .filter(|record| record.status != OutboxStatus::Synced)
                .flat_map(recorded_paths)
                .filter(|path| !path.is_empty())
                .collect();
            let folders = open.iter().filter_map(|path| path.split('/').next());
            let recorded = folders.chain(open.iter().copied());
            let recorded = recorded.map(|path| self.work.join(path));
            let scanned = ["tasks", "calendar"].map(|root| (self.work.join(root), true));
            let read = |path| (path, false);
            let own = scanned
                .into_iter()
                .chain([read(tasks)])
                .chain(recorded.map(read));
            let linked = linked.map(read);
            Notes::read(self.work, linked.chain(own))
        })
    }

    /// The deleted task notes. They decide only when no live note has the ID.
    fn trash(&self) -> &Notes {
        let root = self.work.join(".maru/trash/tasks");
        self.trash
            .get_or_init(|| Notes::read(self.work, [(root, false)]))
    }

    /// The live notes with the line of this record.
    fn carriers(&self, record: &OutboxRecord) -> Vec<&Note> {
        let notes = self.notes().all.iter();
        notes.filter(|note| note.has_line_of(record)).collect()
    }

    /// The deleted note with the line of this record.
    fn deleted_carrier(&self, record: &OutboxRecord) -> Option<&Note> {
        let mut notes = self.trash().all.iter();
        notes.find(|note| note.has_line_of(record))
    }

    /// The one note that the line of this record binds it to. The error is why
    /// that is not clear; `so` is what it means for the request.
    fn carrier(&self, record: &OutboxRecord, so: &str) -> Result<Option<&Note>, String> {
        let line = format!("{}: {}", request_key(record.op), record.id);
        let live = self.carriers(record);
        if live.len() > 1 {
            return Err(format!(
                "note_ambiguous: {} have the line \"{line}\", so {so}. Remove it from every note that is not this item; the next sync then tries again",
                names_of(&live),
            ));
        }
        if let Some(deleted) = self.deleted_carrier(record) {
            let live = live.first().map(|note| format!(" and in {}", note.rel));
            return Err(format!(
                "note_in_trash: the line \"{line}\" is in the deleted note {}{}, so {so}. Restore that note, or remove the line from it; the next sync then tries again. If no note needs this request, remove {}",
                deleted.rel,
                live.unwrap_or_default(),
                self.file_of(record),
            ));
        }
        self.notes().sure_of_none(&record.id, so)?;
        self.trash().sure_of_none(&record.id, so)?;
        Ok(live.first().copied())
    }

    /// Every name of every note that an open record may write into: the ones at its
    /// paths, and those with its line or its ID.
    pub(super) fn own_notes(&self) -> Vec<&str> {
        let open = |record: &&OutboxRecord| record.status != OutboxStatus::Synced;
        self.records
            .iter()
            .filter(open)
            .flat_map(|record| {
                let mut notes = self.carriers(record);
                let live = self.notes().all.iter();
                notes.extend(
                    live.filter(|note| recorded_paths(record).any(|path| note.has_name(path))),
                );
                if !record.google_task_id.is_empty() {
                    notes.extend(self.naming(record.op, &record.google_task_id));
                }
                notes
            })
            .flat_map(Note::names)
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
        let line = Note::read(&self.work.join(rel_path), String::new())
            .and_then(|note| request_in(op, &header_of(&note.raw)))
            .filter(|id| Some(id.as_str()) != own_id);
        if let Some(id) = line {
            let other = self.records.iter().find(|other| other.id == id);
            if let Some(other) = other.filter(|other| other.status == OutboxStatus::Syncing) {
                return Some(no_result_yet(other, rel_path));
            }
            let key = request_key(op);
            // A line is written before the call, so it proves nothing about a
            // record that Google refused or that was never sent.
            let unsent = other.filter(|other| {
                other.google_task_id.is_empty()
                    && !needs_check(other)
                    && other.status != OutboxStatus::Synced
            });
            if let Some(other) = unsent {
                return Some(format!(
                    "insert_waits: {rel_path} has the line \"{key}: {id}\" of an earlier request that is not settled yet, so nothing was sent. Settle that request first, or delete the line here if it belongs to another note. The next sync then tries again. Its record is {}",
                    self.file_of(other),
                ));
            }
            let (app, field) = target(op);
            let item = match other.map(|other| other.google_task_id.as_str()) {
                Some(found) if !found.is_empty() => format!("write its ID {found}"),
                _ => format!("look for it in {app} and write its ID"),
            };
            return Some(format!(
                    "insert_waits: {rel_path} has the line \"{key}: {id}\", so Google may already have this item and nothing was sent. If it does, {item} into the note as {field}. If that line belongs to another note, delete it here. The next sync then tries again"
                ));
        }
        // The older request may know the note under another of its names.
        let mut live = self.notes().all.iter();
        let note = live.find(|note| note.has_name(rel_path));
        let is_same = |other: &OutboxRecord| {
            may_be_its_note(other, rel_path)
                || note.is_some_and(|note| {
                    let mut names = note.names();
                    names.any(|name| may_be_its_note(other, name))
                })
        };
        self.records
            .iter()
            .find(|other| {
                other.op == op
                    && Some(other.id.as_str()) != own_id
                    && unresolved_insert(other)
                    && is_same(other)
                    && self.carriers(other).is_empty()
            })
            .map(|other| {
                if other.status == OutboxStatus::Syncing {
                    return no_result_yet(other, rel_path);
                }
                format!(
                    "insert_waits: Google may already have an item for {path}, and no live note has the line \"{key}: {id}\" of that request, so nothing was sent. Settle the older record of {path} first, or add that line to the note it belongs to; the next sync then tries again",
                    path = other.sent_from.as_deref().unwrap_or(&other.task_path),
                    key = request_key(op),
                    id = other.id,
                )
            })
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

    /// Why a chosen row stays, by the notes of now.
    pub(super) fn held_now(&self, record: &OutboxRecord) -> String {
        match self.decide(record) {
            Decision::Hold(reason) if insert_unconfirmed(record) => reason,
            _ => held_reason(record),
        }
    }

    /// The stored text of a held unknown insert does not ask to look in Google yet,
    /// or no longer says what stands in the way of its note.
    pub(super) fn reason_changed(&self, record: &OutboxRecord) -> bool {
        let stored = record.last_error.as_deref().unwrap_or_default();
        record.status == OutboxStatus::AuthBlocked
            && insert_unconfirmed(record)
            && (!asks_for_check(stored)
                || note_detail(&self.held_now(record)) != note_detail(stored))
    }

    /// The note at this path has the line of this open insert.
    pub(crate) fn carried_by(&self, record: &OutboxRecord, rel: &str) -> bool {
        unresolved_insert(record) && self.carriers(record).iter().any(|note| note.has_name(rel))
    }

    /// Why the calendar of the event that the note at this path names is not the one
    /// of the scan.
    pub(crate) fn event_elsewhere(&self, rel: &str, id: &str, calendar: &str) -> Option<String> {
        let mut live = self.notes().all.iter();
        let note = live.find(|note| note.has_name(rel))?;
        let op = OutboxOp::CalendarUpsert;
        if note.link(op).is_some_and(|link| link.container.is_none()) {
            // Only the row of an insert says that the event is in another one.
            if let Err(reason) = self.outbox(note_check::NOT_SENT) {
                return Some(reason);
            }
        }
        if request_in(op, &note.header).is_some() {
            return None;
        }
        self.made_elsewhere(op, id, note, Some(calendar), note_check::NOT_SENT)
    }

    /// The next run would take the note at this path as the one of this request.
    /// Once the request was sent, only its line leads to the note. The request may
    /// know the note under another of its names.
    pub(crate) fn is_at(&self, record: &OutboxRecord, rel: &str) -> bool {
        let carriers = self.carriers(record);
        let carried = carriers.iter().any(|note| note.has_name(rel));
        let mut live = self.notes().all.iter();
        let note = live.find(|note| note.has_name(rel));
        let is_here = |path: &str| path == rel || note.is_some_and(|note| note.has_name(path));
        if unresolved_insert(record) {
            // Google may have the item, so every recorded path stays taken.
            let recorded = recorded_paths(record).any(is_here);
            return recorded && (carried || carriers.is_empty());
        }
        carried || carriers.is_empty() && record.sent_from.is_none() && is_here(&record.task_path)
    }
}

/// Why a request waits for a file of the outbox. `unread` is that file with the
/// error, and `so` is what it means for the request.
fn outbox_unreadable(unread: &str, so: &str) -> String {
    format!("insert_waits: Maru cannot read the outbox record {unread}, which may be an insert of the same note, so {so}. Look for its item in Google, then repair or remove that file; the next sync then tries again")
}

/// Every record of the outbox, or the file that cannot be read with the error. A
/// listing that skips files cannot establish that no earlier insert exists.
fn all_records(work: &Path) -> Result<Vec<OutboxRecord>, String> {
    let unread = |file: &str, err: String| format!("{file} ({err})");
    let dir = outbox_dir_for(work);
    let list_failed = |err: std::io::Error| unread(&dir.to_string_lossy(), err.to_string());
    #[cfg(test)]
    OUTBOX_READS.with(|reads| reads.set(reads.get() + 1));
    let mut records = Vec::new();
    // A workspace without a request yet has no such folder.
    if fs::symlink_metadata(&dir).is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound) {
        return Ok(records);
    }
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
            .map_err(|err| unread(&path.to_string_lossy(), err))?;
        records.push(record);
    }
    records.iter_mut().for_each(fill_wire_fields);
    records.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(records)
}

/// Decide one record. Call it under the workspace lock, right before the claim.
/// ponytail: each row reads the notes again; share one reading per run if large
/// workspaces make a sync slow. Without gws, `hold_record` does.
pub(super) fn decide(work: &Path, record: &OutboxRecord) -> Decision {
    // One reading gives the records and says whether it is complete: an insert that
    // only a second one finds would not count as an earlier one.
    let outbox = all_records(work);
    let records = match &outbox {
        Ok(records) => records.clone(),
        Err(_) => list_records(work).unwrap_or_default(),
    };
    let mut guard = InsertGuard::new(work, &records);
    guard.outbox = OnceCell::from(outbox);
    guard.decide(record)
}

/// The note that this request would be sent for now, and its text. The error is
/// why nothing would be sent.
pub(crate) fn note_to_send(work: &Path, record: &OutboxRecord) -> Result<(String, String), String> {
    match decide(work, record) {
        Decision::Send(call, raw) => Ok((call.task_path, raw)),
        Decision::Hold(reason) => Err(reason),
        Decision::Settle | Decision::WriteBack => {
            Err("This request needs no call any more. The next sync ends it".into())
        }
    }
}

/// Why Maru may not put `updated` in the place of `raw`. Otherwise the real path of
/// the note and, for a managed one, its workspace and its path there. Asked before a
/// call for a write that its answer brings, and by every write before it leaves a trace.
fn check_write(
    workspace: &AtaskWorkspaceLock,
    work: &Path,
    op: OutboxOp,
    rel_path: &str,
    raw: &str,
    updated: &str,
) -> Result<(PathBuf, Option<(String, String)>), String> {
    if let (Ok(_), Err(cause)) = (strict_header(raw), strict_header(updated)) {
        return Err(format!("Maru cannot change the header of {rel_path} without damage ({cause}). Write the header with one \"key: value\" on each line"));
    }
    let mut path = work.join(rel_path);
    if path.is_symlink() {
        // The replace swaps the file at a path, which would end the link.
        path = path
            .canonicalize()
            .map_err(|err| format!("Cannot follow the link {rel_path}: {err}"))?;
    }
    let current = workspace.check_revision(&path, &revision_for(raw));
    current.map_err(|err| name_conflict(op, rel_path, err))?;
    let managed = managed_note(&path)?;
    if let Some((vault, note)) = &managed {
        // The same as for an edit of its header in the app.
        validate_managed_write(vault, note, updated).map_err(|err| {
            format!("{rel_path} is the managed note {note} of the workspace {vault}, and it does not have the properties that this workspace asks for ({err}). Correct them in that note")
        })?;
    }
    Ok((path, managed))
}

/// A conflict names what to do next for this kind of request.
fn name_conflict(op: OutboxOp, rel_path: &str, err: String) -> String {
    if op.is_calendar() {
        crate::calendar_sync::name_note(err, rel_path)
    } else {
        err
    }
}

/// Every write into a note goes through here.
pub(crate) fn replace_note(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    op: OutboxOp,
    rel_path: &str,
    raw: &str,
    updated: &str,
) -> Result<(), String> {
    let (path, managed) = check_write(workspace, work, op, rel_path, raw, updated)?;
    if let Some((vault, note)) = managed {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let summary = "managed-write auto snapshot";
        write_version_snapshot_in_transaction(lease, &vault, &note, &stem, raw, summary).map_err(
            |err| format!("Maru cannot store a version of the managed note {note} in {vault}/.maru/versions ({err}). Check that Maru can write into that folder"),
        )?;
    }
    let written = workspace.replace(&path, raw, updated);
    written.map_err(|err| name_conflict(op, rel_path, err))
}

/// Why the answer of Google to a change of an item could not be written into its
/// note, so that nothing is sent. What else could stop that write, `decide` judges.
pub(super) fn check_answer_writes(
    workspace: &AtaskWorkspaceLock,
    work: &Path,
    call: &OutboxRecord,
) -> Result<(), String> {
    let check = |rel: &str, raw: &str, updated: Result<String, String>| {
        let checked = updated.and_then(|updated| {
            if updated != raw {
                check_write(workspace, work, call.op, rel, raw, &updated)?;
            }
            Ok(())
        });
        checked.map_err(|err| {
            format!("note_unwritable: Maru cannot write the answer of Google into {rel} ({err}), so nothing was sent. Correct that note; the next sync then tries again")
        })
    };
    if call.op == OutboxOp::CalendarDelete {
        let guard = InsertGuard::new(work, std::slice::from_ref(call));
        for note in guard.naming(call.op, &call.google_task_id) {
            if let Ok(Some(_)) = link_to_item(work, call, &note.raw) {
                let updated = crate::calendar_sync::without_event(&note.rel, &note.raw);
                check(&note.rel, &note.raw, updated)?;
            }
        }
    } else if call.op.creates_remote() {
        if let Ok(Some((rel, raw))) = note_to_link(work, call) {
            check(&rel, &raw, with_provider_ids(call, &raw))?;
        }
    }
    Ok(())
}

/// Write the line of an insert into its note, before the call. Returns the new text
/// when the line was not there yet. The error is the reason to hold the record.
pub(super) fn mark_note(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
    raw: &str,
) -> Result<Option<String>, String> {
    with_request(raw, record)
        .and_then(|marked| {
            if marked == raw {
                // The ID is written later, also into a note that has the line.
                check_write(workspace, work, record.op, &record.task_path, raw, raw)?;
                return Ok(None);
            }
            replace_note(workspace, lease, work, record.op, &record.task_path, raw, &marked)?;
            Ok(Some(marked))
        })
        .map_err(|err| {
            format!(
                "insert_note_unwritable: Maru cannot write this request into {} ({err}), so nothing was sent. Restore the note, its header or its permissions; the next sync then tries again",
                record.task_path
            )
        })
}

/// Why this request may not be sent: its note is no longer the text that was
/// judged. A request that no note decides has no such text.
pub(super) fn note_changed(work: &Path, call: &OutboxRecord, raw: &str) -> Option<String> {
    let rel = &call.task_path;
    let same = || fs::read_to_string(work.join(rel)).is_ok_and(|now| now == raw);
    (!raw.is_empty() && !same()).then(|| {
        format!("note_changed: {rel} changed while Maru read it, so nothing was sent. The next sync tries again")
    })
}

/// The note with the line of this record, which must be readable there: only the
/// line binds the request to its note.
fn with_request(raw: &str, record: &OutboxRecord) -> Result<String, String> {
    let key = request_key(record.op);
    match request_in(record.op, &header_of(raw)) {
        Some(other) if other != record.id => {
            return Err(format!(
                "it has the line \"{key}: {other}\" of another request"
            ));
        }
        // The line may be written in another way, for example with quotes.
        Some(_) if strict_header(raw).is_ok() => return Ok(raw.to_string()),
        _ => {}
    }
    let line = FrontmatterValue::String(record.id.clone());
    let marked = update_frontmatter_content(raw, key, Some(line))?;
    let read = strict_header(&marked).map(|header| request_in(record.op, &header));
    match read {
        Ok(Some(id)) if id == record.id => Ok(marked),
        read => Err(format!(
            "the header cannot take the line \"{key}: {}\" ({}). Write the header with one \"key: value\" on each line",
            record.id,
            read.err()
                .unwrap_or_else(|| "Maru cannot read the line back".into()),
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

/// The part of a stored error that Google or gws wrote. The other part names a
/// path, which the text rules must not read.
pub(super) fn answer_in(error: &str) -> &str {
    error
        .find(&format!("\n{LINE_KEPT}"))
        .map_or(error, |at| &error[..at])
}

/// Why this record is held now. While the line of a refused insert may still be
/// in a note, the answer of Google stays in front of the newest reason.
pub(super) fn held_text(guard: &InsertGuard, record: &OutboxRecord, reason: String) -> String {
    let stored = record.last_error.as_deref().unwrap_or_default();
    let answer = answer_in(stored);
    if answer.len() == stored.len() || matches!(guard.carrier(record, ""), Ok(None)) {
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
    note: &Note,
    record: &OutboxRecord,
) -> Result<(), String> {
    let write = || -> Result<(), String> {
        lease.ensure_covered([work.join(&note.rel)])?;
        let updated = without_request(&note.raw, record)?;
        if updated == note.raw {
            return Ok(());
        }
        replace_note(
            workspace, lease, work, record.op, &note.rel, &note.raw, &updated,
        )
    };
    write().map_err(|err| line_kept(record, &note.rel, &err))
}

fn line_kept(record: &OutboxRecord, rel_path: &str, err: &str) -> String {
    format!(
        "{LINE_KEPT} \"{}: {}\" from {rel_path} ({err}). Check the permissions of the note or remove the line yourself; the next sync then tries again",
        request_key(record.op),
        record.id,
    )
}

/// Remove the line of an insert that ends with nothing created, also from a note
/// that moved within the folders the guard reads. When several notes have the line,
/// each keeps it until a person says which one is the item. That is so for a note in
/// the trash too, which Maru does not write.
pub(super) fn unmark_refused(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
) -> Result<(), String> {
    let guard = InsertGuard::new(work, std::slice::from_ref(record));
    let line = format!("{LINE_KEPT} \"{}: {}\"", request_key(record.op), record.id);
    // While a note that may have the line cannot be read, its record is the only
    // proof that nothing was created. A copy does not stand in for that note.
    let kept = "the line may still be there and Maru keeps this request";
    let mut carriers = guard.carriers(record);
    if !carriers.is_empty() {
        carriers.extend(guard.deleted_carrier(record));
    }
    for notes in [guard.notes(), guard.trash()] {
        notes.sure_of_none(&record.id, kept).map_err(|reason| {
            let reason = reason.trim_start_matches("note_unreadable: ");
            format!("{line}. {reason}")
        })?;
    }
    if carriers.len() > 1 {
        return Err(format!(
            "{line}, because {} have it and Maru cannot say which one is the item. Remove it from every note that is not this item; the next sync then tries again",
            names_of(&carriers),
        ));
    }
    for note in &carriers {
        unmark_note(workspace, lease, work, note, record)?;
    }
    match guard.deleted_carrier(record) {
        None => Ok(()),
        Some(note) => Err(format!(
            "{line} from {}, because Maru does not write into the trash. Restore that note or remove the line yourself; the next sync then tries again",
            note.rel,
        )),
    }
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
        .try_for_each(|note| unmark_note(workspace, lease, work, note, record))
}

/// The person wrote only the ID into the note with the line of an unknown insert.
/// The item is in the list or calendar of the record, not in the default one.
fn keep_container(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
) -> Result<(), String> {
    let guard = InsertGuard::new(work, std::slice::from_ref(record));
    // The ID was there when the request was judged. An editor may have saved an
    // older text since, and then nothing answers the insert.
    let Some((note, link)) = guard.answer(record)? else {
        return Err("no note has its ID by now".into());
    };
    let (container, key) = container_of(record);
    let Some(container) = sent_to(record.op, container.as_deref()) else {
        return Ok(());
    };
    if link.container.is_some() {
        return Ok(());
    }
    let (rel, raw) = (note.rel.as_str(), note.raw.as_str());
    lease.ensure_covered([work.join(rel)])?;
    let unmarked = without_request(raw, record)?;
    let updated = update_frontmatter_content(
        &unmarked,
        key,
        Some(FrontmatterValue::String(container.to_string())),
    )?;
    replace_note(workspace, lease, work, record.op, rel, raw, &updated).map_err(|err| {
        if unmarked != raw {
            return line_kept(record, rel, &err);
        }
        format!(
            "Maru cannot write \"{key}: {container}\" into {rel} ({err}). Check the permissions of the note or write the line yourself; the next sync then tries again"
        )
    })
}

/// The ID and the list or calendar that a note names.
pub(crate) fn link_of(op: OutboxOp, raw: &str) -> (Option<String>, Option<String>) {
    match link_in(op, &header_of(raw)) {
        Some(link) => (Some(link.id), link.container),
        None => (None, None),
    }
}

/// The one note that gets what `call` brought, with the text that says so. None
/// when the record owes no note anything. An error when it does and several notes
/// have the ID: a completion of one without its list would go to the default one.
pub(super) fn note_to_link(
    work: &Path,
    call: &OutboxRecord,
) -> Result<Option<(String, String)>, String> {
    let guard = InsertGuard::new(work, std::slice::from_ref(call));
    let (container, key) = container_of(call);
    if container.is_some() && call.link_pending != Some(true) {
        // The note of the item may have become unreadable during the call, so that
        // only a copy of it is left. For a new item its line leads to the note.
        guard.sure_of_none(&call.google_task_id, note_check::NOT_CLEAR)?;
    }
    let note = match guard.with_id(call)?.as_slice() {
        [note] => {
            if call.link_pending == Some(true) {
                guard.carrier(call, note_check::NOT_CLEAR)?;
            }
            *note
        }
        [] if call.link_pending == Some(true) => guard.note_with_line(call)?,
        naming => {
            let mut links = naming.iter().filter_map(|note| note.link(call.op));
            let owed = links.any(|link| link.container.is_none());
            if let Some(container) = container.as_ref().filter(|_| owed) {
                let so = format!("Maru cannot say which one gets \"{key}: {container}\"");
                note_check::one(&call.google_task_id, naming, &so)?;
            }
            return Ok(None);
        }
    };
    let rel = note.path_for(call.op).to_string();
    Ok(Some((rel, note.raw.clone())))
}

/// False when the note of this call has moved, so that what is at its old path
/// says nothing about it.
pub(super) fn note_stayed(work: &Path, call: &OutboxRecord) -> bool {
    let guard = InsertGuard::new(work, std::slice::from_ref(call));
    let notes = if call.google_task_id.is_empty() {
        guard.carriers(call)
    } else {
        guard.naming(call.op, &call.google_task_id)
    };
    notes.is_empty() || notes.iter().any(|note| note.has_name(&call.task_path))
}

/// Google has no item for this insert, so its line says nothing once the record
/// ends.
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
/// link asks this about the text that it replaces. It removes both spellings, so
/// the error is that they differ: one of them is the link to something else.
pub(super) fn link_to_item(
    work: &Path,
    call: &OutboxRecord,
    raw: &str,
) -> Result<Option<Link>, String> {
    let header = header_of(raw);
    let Some(link) = link_in(call.op, &header) else {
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
    if !same || !names_id(call.op, &header, &call.google_task_id) {
        return Ok(None);
    }
    for keys in link_keys(call.op) {
        one_value(&header, keys)?;
    }
    Ok(Some(link))
}

/// The event is gone. Every note that names it loses its ID, wherever that note
/// is now. A note that names another calendar by now has another event.
pub(super) fn settle_deleted_event(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    call: &OutboxRecord,
) -> Result<(), String> {
    let kept = "Maru keeps the link of the deleted event for now";
    // The person may have written the ID into the note of an unknown insert during
    // the call, so the requests are read again.
    let records = all_records(work).map_err(|unread| outbox_unreadable(&unread, kept))?;
    let guard = InsertGuard::new(work, &records);
    // Without its link in the ledger, the scan cannot ask for this delete again.
    guard.sure_of_none(&call.google_task_id, kept)?;
    // Every note is judged before the first one changes.
    let mut linked = Vec::new();
    for note in guard.naming(call.op, &call.google_task_id) {
        let link = link_to_item(work, call, &note.raw);
        if link
            .map_err(|err| format!("{err} ({})", note.rel))?
            .is_none()
        {
            continue;
        }
        guard.answers_no_insert(call, note, kept)?;
        lease.ensure_covered([work.join(&note.rel)])?;
        linked.push(note);
    }
    for note in linked {
        crate::calendar_sync::forget_event(workspace, lease, work, &note.rel, &note.raw)?;
    }
    crate::calendar_sync::forget_ledger_event(work, &call.google_task_id)
}

/// Google does not have the item where Maru looked. Only its own code says so: the
/// words "not found" are also in the error of a missing gws and in other answers.
pub(super) fn item_gone(detail: &str) -> bool {
    let code = crate::gmail_gws::gws_error_code(detail);
    matches!(code, Some(404 | 410))
}

/// Google does not have the item of this update where Maru looked. The item may be
/// in another list or calendar, so Maru changes nothing and says in front of the
/// answer what the person can do.
pub(super) fn with_next_step(call: &OutboxRecord, detail: String) -> String {
    if !call.op.creates_remote() || call.google_task_id.is_empty() || !item_gone(&detail) {
        return detail;
    }
    let (app, field) = target(call.op);
    let (container, key) = container_of(call);
    let (place, item, again) = if call.op.is_calendar() {
        let again = "a later calendar sync then makes a new event";
        ("calendar", "event", again)
    } else {
        ("list", "task", "saving the task again then makes a new one")
    };
    format!(
        "item_not_found: {app} does not have {id} in {looked}, so {rel} was not changed and no new item was made. If the item is in another {place}, write that one into the note as {key}. If {field} is wrong, correct it; this request then ends without a call, and the next change of the {item} goes to the right one. If it is gone and you want a new one, remove {field} from the note; {again}. After the change, retry this request\n{detail}",
        id = call.google_task_id,
        looked = container.as_deref().unwrap_or(place),
        rel = call.task_path,
    )
}
