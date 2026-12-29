//! Which note a queued request belongs to, and whether that note still asks for
//! it (#790). A path never identifies a note by itself.

use super::*;
use crate::calendar_sync::EventRules;
use crate::tasks::{
    bucket_from_task_path, resolve_tasks_root, task_status_from_content, TaskBucket, TaskStatus,
};
use crate::web_actions::task_payload;

pub(in crate::today_outbox) enum Decision {
    /// Send this request. It has the note and the text of now; the stored record
    /// keeps what was queued.
    Send(Box<OutboxRecord>),
    /// Nothing is left to send.
    Settle,
    /// Google has the item and only this note lacks its ID.
    WriteBack,
    /// No call; the text names the reason and the next step.
    Hold(String),
}

/// The status of a task note, by the rules of the task list: a note without one
/// has the status of its folder.
fn status_of(work: &Path, rel: &str, raw: &str) -> TaskStatus {
    let root = crate::maru_dir::configured_tasks_root(work);
    let bucket = resolve_tasks_root(work, root.as_deref().unwrap_or("tasks"))
        .and_then(|root| bucket_from_task_path(&root, &work.join(rel)));
    task_status_from_content(raw, bucket.unwrap_or(TaskBucket::Active))
}

/// What a search before a call says when it could not read every note.
const NOT_SENT: &str = "nothing was sent";

fn joined<'n>(rels: impl IntoIterator<Item = &'n str>) -> String {
    rels.into_iter().collect::<Vec<_>>().join(" and ")
}

impl InsertGuard<'_> {
    pub(in crate::today_outbox) fn decide(&self, record: &OutboxRecord) -> Decision {
        let decided = if insert_unconfirmed(record) {
            if self.answered(record) {
                Ok(Decision::Settle)
            } else {
                Err(held_reason(record))
            }
        } else if link_pending(record) {
            self.owed(record)
        } else if record.google_task_id.is_empty() && record.op.creates_remote() {
            self.never_sent(record)
        } else {
            self.linked(record)
        };
        // A file of the outbox that cannot be read may be the insert of this note.
        let decided = decided.and_then(|decision| match &decision {
            Decision::Send(call) if call.op.creates_remote() && call.google_task_id.is_empty() => {
                all_records(self.work).map(|_| decision)
            }
            _ => Ok(decision),
        });
        decided.unwrap_or_else(Decision::Hold)
    }

    /// The notes whose header names this ID.
    pub(super) fn naming(&self, op: OutboxOp, id: &str) -> Vec<&str> {
        let notes = self.notes().naming(op, id);
        notes.iter().map(|note| note.rel.as_str()).collect()
    }

    pub(super) fn sure_of_none(&self, needle: &str, so: &str) -> Result<(), String> {
        self.notes().sure_of_none(needle, so)
    }

    /// A note as the scan found it. One that changed since then is left for the
    /// next sync.
    fn read(&self, rel: &str) -> Result<Note, String> {
        let now = Note::read(&self.work.join(rel), rel.to_string());
        let cause = now
            .as_ref()
            .map_or(Some("it is gone"), |note| note.fault.as_deref());
        if let Some(cause) = cause {
            return Err(format!("note_unreadable: Maru cannot read {rel} ({cause}), so nothing was sent. Check the note and its permissions; the next sync then tries again"));
        }
        let scanned = self.notes().all.iter().find(|note| note.rel == rel);
        now.filter(|now| scanned.is_none_or(|note| note.raw == now.raw))
            .ok_or_else(|| format!(
                "note_changed: {rel} changed while Maru read it, so nothing was sent. The next sync tries again"
            ))
    }

    /// Google has the item; its ID is not in a note yet. No call is needed.
    fn owed(&self, record: &OutboxRecord) -> Result<Decision, String> {
        let id = &record.google_task_id;
        if !self.naming(record.op, id).is_empty() {
            // Records from older versions may still have an update to send.
            return match record.link_pending {
                Some(true) => Ok(Decision::Settle),
                _ => self.linked(record),
            };
        }
        if record.link_pending.is_none() {
            // An older version stored the same error for an update.
            self.sure_of_none(id, NOT_SENT)?;
        }
        self.note_with_line(record).map(|_| Decision::WriteBack)
    }

    /// The one note with the line of an insert whose ID no note has.
    pub(super) fn note_with_line(&self, record: &OutboxRecord) -> Result<String, String> {
        let id = &record.google_task_id;
        let (app, field) = target(record.op);
        let line = format!("{}: {}", request_key(record.op), record.id);
        let so = format!("{id}, the ID that {app} gave this item, is not in a note yet");
        let carriers = self.carriers(record);
        if carriers.len() < 2 {
            self.sure_of_none(&record.id, &so)?;
        }
        match carriers.as_slice() {
            [note] => match note.link(record.op) {
                None => Ok(note.rel.clone()),
                Some(other) => Err(format!(
                    "note_relinked: {rel} sent this item, which {app} has as {id}, but the note names {other}. Write the right ID into the note as {field}, or remove the line \"{line}\" from it and {id} from {app}; the next sync then tries again",
                    rel = note.rel,
                    other = other.id,
                )),
            },
            [] => {
                self.sure_of_none(id, &so)?;
                Err(format!(
                    "note_missing: {app} has this item as {id}, but no note has the line \"{line}\" of its request. Write {id} into its note as {field}; the next sync then ends this request"
                ))
            }
            several => Err(format!(
                "note_ambiguous: {app} has this item as {id}, and {notes} both have the line \"{line}\" of its request, so the ID was not written. Remove that line from the note that is not this item; the next sync then writes the ID",
                notes = joined(several.iter().map(|note| note.rel.as_str())),
            )),
        }
    }

    /// An insert that Google has not seen.
    fn never_sent(&self, record: &OutboxRecord) -> Result<Decision, String> {
        let line = format!("{}: {}", request_key(record.op), record.id);
        let name_it = |cause: String| {
            format!("note_unclear: {cause}, so nothing was sent. Add the line \"{line}\" to the header of the note this request belongs to; the next sync then sends it. If no note needs it, remove {file}", file = self.file_of(record))
        };
        let carriers = self.carriers(record);
        if carriers.len() < 2 {
            self.sure_of_none(&record.id, NOT_SENT)?;
        }
        let rel = match carriers.as_slice() {
            [note] => note.rel.as_str(),
            [] => record.task_path.as_str(),
            several => {
                return Err(format!(
                    "note_ambiguous: {} both have the line \"{line}\", so nothing was sent. Remove it from the note that is not this item; the next sync then tries again",
                    joined(several.iter().map(|note| note.rel.as_str())),
                ))
            }
        };
        if rel.is_empty() || !self.work.join(rel).is_file() {
            if record.op.is_calendar() {
                // The next scan plans the event of a note that moved.
                return Ok(Decision::Settle);
            }
            return Err(name_it(format!("no note is at \"{rel}\"")));
        }
        let found = self.read(rel)?;
        if let Some(link) = found.link(record.op) {
            if record.op.is_calendar() {
                return Ok(Decision::Settle);
            }
            let mut update = record.clone();
            update.google_task_id = link.id;
            return self.linked(&update);
        }
        if let Some(reason) = self.blocker(record.op, rel, Some(&record.id)) {
            return Err(reason);
        }
        let named = !carriers.is_empty();
        if record.op.is_calendar() {
            let wanted = EventRules::load(self.work)
                .map_err(settings_unreadable)?
                .event(rel, &found.header, record.calendar_id.as_deref());
            return Ok(match wanted {
                Some((event, calendar)) if named || record.calendar.as_ref() == Some(&event) => {
                    let mut call = record.clone();
                    call.task_path = found.rel;
                    call.calendar = Some(event);
                    call.calendar_id = calendar.or(call.calendar_id);
                    Decision::Send(Box::new(call))
                }
                // The next scan plans what the note asks for now.
                _ => Decision::Settle,
            });
        }
        let now = task_payload(&found.raw, rel);
        let queued = |record: &OutboxRecord| {
            record
                .payload
                .as_ref()
                .is_some_and(|payload| payload.title == now.title)
        };
        if !named && !queued(record) {
            // A newer request for this path shows that the note was renamed.
            let renamed = self.records.iter().any(|other| {
                other.id != record.id
                    && other.op == OutboxOp::Upsert
                    && other.task_path == record.task_path
                    && other.status != OutboxStatus::Synced
                    && other.created_at >= record.created_at
                    && queued(other)
            });
            if !renamed {
                return Err(name_it(format!(
                    "{rel} has another title than this request"
                )));
            }
            if let Some(other) = self.unlinked_with_title(record, rel)? {
                return Err(name_it(format!(
                    "both {rel} and {other} may be the note of this request"
                )));
            }
        }
        Ok(Decision::Send(Box::new(task_call(record, found, now))))
    }

    /// Another note without an ID that still has the title of this request.
    fn unlinked_with_title(
        &self,
        record: &OutboxRecord,
        rel: &str,
    ) -> Result<Option<&str>, String> {
        let Some(payload) = &record.payload else {
            return Ok(None);
        };
        self.sure_of_none(&payload.title, NOT_SENT)?;
        let same = self.notes().all.iter().find(|note| {
            note.rel != rel
                && note.link(record.op).is_none()
                && task_payload(&note.raw, &note.rel).title == payload.title
        });
        Ok(same.map(|note| note.rel.as_str()))
    }

    fn file_of(&self, record: &OutboxRecord) -> String {
        let path = record_path(self.work, &record.id);
        let rel = path.strip_prefix(self.work).unwrap_or(&path);
        rel.to_string_lossy().replace('\\', "/")
    }

    /// A request for an item that has an ID.
    fn linked(&self, record: &OutboxRecord) -> Result<Decision, String> {
        let (op, id) = (record.op, record.google_task_id.as_str());
        if let Some(other) = self.records.iter().find(|other| {
            other.id != record.id
                && other.status == OutboxStatus::Syncing
                && other.op.is_calendar() == op.is_calendar()
                && !id.is_empty()
                && other.google_task_id == id
        }) {
            return Err(format!(
                "insert_waits: the request {} for the same item {id} has no result yet, so nothing was sent. The next sync tries again",
                other.id
            ));
        }
        let mut naming = self.naming(op, id);
        // The recorded path is only a preference between notes that agree.
        naming.sort_by_key(|rel| *rel != record.task_path);
        // One note is not all of them: the unread one may ask for something else.
        self.sure_of_none(id, NOT_SENT)?;
        if naming.is_empty() && op.creates_remote() && !self.carriers(record).is_empty() {
            // Maru took the gone ID out of the note and stopped before it cleared
            // the record.
            let mut again = record.clone();
            again.google_task_id.clear();
            return self.never_sent(&again);
        }
        if op.is_calendar() {
            return self.linked_event(record, &naming);
        }
        if op == OutboxOp::Delete {
            if !naming.is_empty() {
                return Ok(Decision::Settle);
            }
            let mut call = record.clone();
            call.google_task_list_id = self.container(record, &self.trashed(id)?)?;
            return Ok(Decision::Send(Box::new(call)));
        }
        if naming.is_empty() {
            return self.unnamed_task(record);
        }
        let notes = naming
            .iter()
            .map(|rel| self.read(rel))
            .collect::<Result<Vec<_>, _>>()?;
        let differ = || {
            format!(
                "note_ambiguous: {} name the same Google item {id} and ask for different things, so nothing was sent. Remove the ID from the note that is not this item; the next sync then tries again",
                joined(naming.iter().copied()),
            )
        };
        let list_in = |found: &Note| found.link(op).and_then(|link| link.container);
        if op == OutboxOp::Upsert {
            let asked = |found: &Note| {
                let payload = task_payload(&found.raw, &found.rel);
                (payload.title, payload.due, list_in(found))
            };
            let first = asked(&notes[0]);
            if notes.iter().any(|found| asked(found) != first) {
                return Err(differ());
            }
        } else {
            let status = |found: &Note| status_of(self.work, &found.rel, &found.raw);
            let wanted = |found: &Note| match op {
                OutboxOp::Complete => status(found) == TaskStatus::Done,
                _ => !matches!(status(found), TaskStatus::Done | TaskStatus::Cancelled),
            };
            let asking = notes.iter().filter(|found| wanted(found)).count();
            if asking == 0 {
                return Ok(Decision::Settle);
            }
            let list = list_in(&notes[0]);
            if asking < notes.len() || notes.iter().any(|found| list_in(found) != list) {
                return Err(differ());
            }
        }
        let mut record = record.clone();
        record.google_task_list_id = self.container(&record, &notes.iter().collect::<Vec<_>>())?;
        let found = notes.into_iter().next().ok_or("note_missing")?;
        let now = task_payload(&found.raw, &found.rel);
        Ok(Decision::Send(Box::new(task_call(&record, found, now))))
    }

    /// The list or calendar of an item for the notes that have its ID: the one
    /// they name, else the one of the request that made the item, while they still
    /// have its line, else the one of this request. An update stores the default
    /// one when its note names none, so that one alone proves nothing.
    fn container(&self, record: &OutboxRecord, notes: &[&Note]) -> Result<Option<String>, String> {
        let (_, field) = container_of(record);
        let mut found: Vec<(&str, Option<String>)> = Vec::new();
        for note in notes {
            let rel = note.rel.as_str();
            let named = note.link(record.op).and_then(|link| link.container);
            if named.is_some() {
                found.push((rel, named));
                continue;
            }
            let Some(id) = request_in(record.op, &note.header) else {
                continue;
            };
            match self.records.iter().find(|other| other.id == id) {
                Some(insert) => found.push((rel, container_of(insert).0.clone())),
                None if !record.op.creates_remote() && container_of(record).0.is_some() => {}
                None => return Err(format!(
                    "container_unknown: {rel} names no {field}, and Maru cannot read the request \"{key}: {id}\" that made this item, so nothing was sent. Write the {field} of the item into the note; the next sync then tries again",
                    key = request_key(record.op),
                )),
            }
        }
        match found.split_first() {
            None => Ok(container_of(record).0.clone()),
            Some(((_, first), rest)) if rest.iter().all(|(_, other)| other == first) => {
                Ok(first.clone())
            }
            Some(_) => Err(format!(
                "note_ambiguous: {} name the same Google item {} and another {field}, so nothing was sent. Correct the {field} or remove the ID from the note that is not this item; the next sync then tries again",
                joined(found.iter().map(|(rel, _)| *rel)),
                record.google_task_id,
            )),
        }
    }

    /// The deleted task notes that name this ID.
    fn trashed(&self, id: &str) -> Result<Vec<&Note>, String> {
        self.trash().sure_of_none(id, NOT_SENT)?;
        Ok(self.trash().naming(OutboxOp::Upsert, id))
    }

    /// An update, a completion or a reopen of a task that no note names.
    fn unnamed_task(&self, record: &OutboxRecord) -> Result<Decision, String> {
        let id = record.google_task_id.as_str();
        let trashed = self.trashed(id)?;
        if record.op == OutboxOp::Complete {
            // The trash keeps no bucket; the request has the folder of the note.
            let done: Vec<_> = trashed
                .iter()
                .copied()
                .filter(|note| {
                    status_of(self.work, &record.task_path, &note.raw) == TaskStatus::Done
                })
                .collect();
            if !done.is_empty() {
                let mut call = record.clone();
                call.google_task_list_id = self.container(record, &done)?;
                return Ok(Decision::Send(Box::new(call)));
            }
        }
        // The person deleted the note or removed the link.
        if !trashed.is_empty()
            || (!record.task_path.is_empty()
                && fs::read_to_string(self.work.join(&record.task_path)).is_ok())
        {
            return Ok(Decision::Settle);
        }
        let (app, field) = target(record.op);
        Err(format!(
            "note_missing: no note names {id}, the {app} item of this request, so nothing was sent. Write {id} into its note as {field}, or remove {file} to drop the request; the next sync then tries again",
            file = self.file_of(record),
        ))
    }

    fn linked_event(&self, record: &OutboxRecord, naming: &[&str]) -> Result<Decision, String> {
        let mut wanted = Vec::new();
        let mut cancelled = Vec::new();
        // The calendar scan does not read a linked bucket, so its notes give no event.
        let scanned = |rel: &&&str| {
            let mut linked = self.notes().all.iter().filter(|note| note.linked);
            !linked.any(|note| note.rel == **rel)
        };
        if !naming.is_empty() {
            let rules = EventRules::load(self.work).map_err(settings_unreadable)?;
            for rel in naming.iter().filter(scanned) {
                let note = self.read(rel)?;
                // The calendar of a delete is the one that has the event, and the
                // rules decide about a calendar that the note names itself.
                let named = note.link(record.op).and_then(|link| link.container);
                let queued = if record.op == OutboxOp::CalendarDelete || named.is_some() {
                    record.calendar_id.clone()
                } else {
                    self.container(record, &[&note])?
                };
                if let Some(event) = rules.event(rel, &note.header, queued.as_deref()) {
                    wanted.push((*rel, event));
                } else if rules.cancelled(rel, &note.header) {
                    cancelled.push(*rel);
                }
            }
        }
        if record.op == OutboxOp::CalendarDelete {
            if !wanted.is_empty() {
                return Ok(Decision::Settle);
            }
            if let Some(calendar) = &record.calendar_id {
                crate::calendar_sync::calendar_named(self.work, calendar)
                    .map_err(settings_unreadable)?
                    .ok_or_else(|| format!(
                        "calendar_read_only: the settings list the calendar {calendar} as read_only, so its event {} was not deleted and nothing was sent. Move that calendar back to `calendars` in workspace.config.yaml; the next sync then deletes the event",
                        record.google_task_id,
                    ))?;
            }
            let mut call = record.clone();
            if let Some(rel) = naming.first() {
                call.task_path = rel.to_string();
            }
            return Ok(Decision::Send(Box::new(call)));
        }
        // The scan reads `tasks` first and skips the copy in `calendar`.
        let in_tasks = |rel: &str| rel.starts_with("tasks/");
        if wanted.iter().any(|(rel, _)| in_tasks(rel)) {
            wanted.retain(|(rel, _)| in_tasks(rel));
            cancelled.retain(|rel| in_tasks(rel));
        }
        let Some((rel, (event, calendar))) = wanted.first() else {
            return Ok(Decision::Settle);
        };
        if !cancelled.is_empty() || wanted.iter().any(|(_, other)| *other != wanted[0].1) {
            return Err(format!(
                "note_ambiguous: {} name the same Google item {} and ask for different things, so nothing was sent. Remove the ID from the note that is not this item, then run the calendar sync again",
                joined(wanted.iter().map(|(rel, _)| *rel).chain(cancelled)),
                record.google_task_id,
            ));
        }
        let mut call = record.clone();
        call.task_path = rel.to_string();
        call.calendar = Some(event.clone());
        call.calendar_id = calendar.clone().or(call.calendar_id);
        Ok(Decision::Send(Box::new(call)))
    }
}

fn settings_unreadable(err: String) -> String {
    format!("settings_unreadable: Maru cannot read the calendar settings ({err}), so nothing was sent. Repair workspace.config.yaml; the next sync then tries again")
}

fn task_call(record: &OutboxRecord, found: Note, now: UpsertPayload) -> OutboxRecord {
    let mut call = record.clone();
    let list = crate::tasks::string_field(&found.header, "googleTaskListId")
        .or_else(|| crate::tasks::string_field(&found.header, "google_task_list_id"));
    call.task_path = found.rel;
    call.google_task_list_id = list.or(call.google_task_list_id);
    if call.op == OutboxOp::Upsert {
        call.payload = Some(now);
    }
    call
}
