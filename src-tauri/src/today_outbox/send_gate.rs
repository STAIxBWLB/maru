//! The check between a queued insert and Google (#788).
//!
//! While the outcome of an insert for a note is unknown, or its new ID is not in
//! the note yet, no other insert is sent for that note. Only an ID written into
//! the note ends an unknown outcome. Ask here and never at a call site: the rule
//! broke each time a place had its own check.

use super::*;
use serde_json::Value as JsonValue;
use std::process::Output;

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
/// created" needs proof: no connection was made, or gws printed a structured
/// 4xx other than 408. The exit code proves nothing, because the npm launcher
/// of gws ends with 1 as well.
pub(crate) fn insert_outcome(output: &Output) -> InsertOutcome {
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
pub(crate) fn output_detail(output: &Output) -> String {
    [output.stderr.as_slice(), output.stdout.as_slice()]
        .into_iter()
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_string())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Stored before the call and kept while the result is unknown.
pub(super) fn unknown_insert_text(op: OutboxOp, detail: &str) -> String {
    let (app, field) = if op.is_calendar() {
        ("Google Calendar", "calendarEventId")
    } else {
        ("Google Tasks", "googleTaskId")
    };
    let text = format!(
        "{PROVIDER_OUTCOME_UNKNOWN} Google may have created this item. Look for it in {app}, and create it there if it is missing. Then write its ID into the note as {field} and sync again; Maru does not send this insert again"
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
    record.op.creates_remote() && record.google_task_id.is_empty() && outcome_unknown(record)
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
/// which keep the file name or add a number each time. Too wide on purpose: a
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

/// The record that stops another insert of this kind for this note.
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

/// The Google ID a note names, with the list or calendar it is in.
struct Link {
    id: String,
    container: Option<String>,
}

fn link_of(op: OutboxOp, path: &Path) -> Option<Link> {
    let raw = fs::read_to_string(path).ok()?;
    let header: JsonValue = crate::tasks::yaml_to_json(&parse_frontmatter(&raw).meta);
    let field = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| crate::tasks::string_field(&header, key))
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

/// The person has written an ID into the note of a held insert. For a note that
/// moved, every note it may have become must name one, so that ending the hold
/// can never let another insert through.
fn note_is_linked(work: &Path, record: &OutboxRecord) -> bool {
    let recorded = work.join(&record.task_path);
    if fs::symlink_metadata(&recorded).is_ok() {
        return link_of(record.op, &recorded).is_some();
    }
    let Some(top) = Path::new(&record.task_path).components().next() else {
        return false;
    };
    let mut found = false;
    for entry in walkdir::WalkDir::new(work.join(top)) {
        let Ok(entry) = entry else {
            return false;
        };
        let path = entry.path();
        let rel = path.strip_prefix(work).unwrap_or(path).to_string_lossy();
        if entry.file_type().is_dir()
            || path.extension().is_none_or(|extension| extension != "md")
            || !may_be_same_note(work, &record.task_path, &rel)
        {
            continue;
        }
        if link_of(record.op, path).is_none() {
            return false;
        }
        found = true;
    }
    found
}

/// A held insert that the next drain settles without a call.
pub(super) fn released(work: &Path, record: &OutboxRecord) -> bool {
    record.status == OutboxStatus::AuthBlocked
        && insert_unconfirmed(record)
        && note_is_linked(work, record)
}

pub(super) enum Gate {
    Send,
    /// Nothing is left to send.
    Settle,
    /// No call; the text names the reason and the next step.
    Hold(String),
}

/// Decide one record. Call it under the workspace lock, right before the claim.
/// An insert whose note got an ID from another record becomes an update of it.
pub(super) fn check(work: &Path, record: &mut OutboxRecord) -> Result<Gate, String> {
    if !record.op.creates_remote() || !record.google_task_id.is_empty() {
        return Ok(Gate::Send);
    }
    if insert_unconfirmed(record) {
        return Ok(if note_is_linked(work, record) {
            Gate::Settle
        } else {
            Gate::Hold(record.last_error.clone().unwrap_or_default())
        });
    }
    // The note still names the item Google no longer has; #790 clears it.
    let recreating = record
        .last_error
        .as_deref()
        .is_some_and(|error| error.starts_with(UPSERT_RECREATING));
    if !recreating {
        if let Some(link) = link_of(record.op, &work.join(&record.task_path)) {
            record.google_task_id = link.id;
            if link.container.is_some() {
                if record.op.is_calendar() {
                    record.calendar_id = link.container;
                } else {
                    record.google_task_list_id = link.container;
                }
            }
            return Ok(Gate::Send);
        }
    }
    let records = list_records(work)?;
    Ok(
        match blocking_insert(
            work,
            &records,
            record.op,
            &record.task_path,
            Some(&record.id),
        ) {
            Some(other) => Gate::Hold(format!(
                "insert_waits: Google may already have an item for {path}, so nothing was sent. Settle the older record of {path} first; the next sync then tries again",
                path = other.task_path
            )),
            None => Gate::Send,
        },
    )
}
