//! Which note a queued request belongs to, and whether that note still asks for
//! it (#790). A path never identifies a note by itself.

use super::*;
use crate::calendar_sync::EventRules;
use crate::tasks::{task_status_from_content, TaskBucket, TaskStatus};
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

struct Found {
    rel: String,
    raw: String,
}

impl Found {
    fn status(&self) -> TaskStatus {
        task_status_from_content(&self.raw, TaskBucket::Active)
    }
}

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
        decided.unwrap_or_else(Decision::Hold)
    }

    /// The notes whose header names this ID.
    pub(super) fn naming(&self, op: OutboxOp, id: &str) -> Vec<&str> {
        self.notes()
            .headers
            .iter()
            .filter(|(_, header)| link_in(op, header).is_some_and(|link| link.id == id))
            .map(|(rel, _)| rel.as_str())
            .collect()
    }

    /// Why Maru cannot say that no note has this ID.
    fn sure_of_none(&self, needle: &str) -> Result<(), String> {
        let notes = self.notes();
        let damaged = notes
            .damaged
            .iter()
            .find(|(_, raw)| raw.contains(needle))
            .map(|(rel, _)| (rel, "its header cannot be read"));
        let unread = notes
            .unread
            .iter()
            .find(|(rel, _)| !notes.damaged.iter().any(|(damaged, _)| damaged == rel))
            .map(|(rel, err)| (rel, err.as_str()));
        match damaged.or(unread) {
            None => Ok(()),
            Some((rel, cause)) => Err(format!(
                "note_unreadable: {rel} may be the note with {needle}, but Maru cannot read it ({cause}), so nothing was sent. Repair that file or its permissions; the next sync then tries again"
            )),
        }
    }

    /// The text of a note that the scan found. A note that changed since then is
    /// left for the next sync.
    fn read(&self, rel: &str) -> Result<Found, String> {
        let raw = fs::read_to_string(self.work.join(rel)).map_err(|err| {
            format!("note_unreadable: Maru cannot read {rel} ({err}), so nothing was sent. Check the note and its permissions; the next sync then tries again")
        })?;
        let scanned = self.notes().headers.iter().find(|(path, _)| path == rel);
        if scanned.is_some_and(|(_, header)| *header != header_of(&raw)) {
            return Err(format!(
                "note_changed: {rel} changed while Maru read it, so nothing was sent. The next sync tries again"
            ));
        }
        Ok(Found {
            rel: rel.to_string(),
            raw,
        })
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
        self.note_with_line(record).map(|_| Decision::WriteBack)
    }

    /// The one note with the line of an insert whose ID no note has.
    pub(super) fn note_with_line(&self, record: &OutboxRecord) -> Result<String, String> {
        let id = &record.google_task_id;
        let (app, field) = target(record.op);
        let line = format!("{}: {}", request_key(record.op), record.id);
        match self.carriers(record).as_slice() {
            [(rel, header)] => match link_in(record.op, header) {
                None => Ok(rel.clone()),
                Some(other) => Err(format!(
                    "note_relinked: {rel} sent this item, which {app} has as {id}, but the note names {other}. Write the right ID into the note as {field}, or remove the line \"{line}\" from it and {id} from {app}; the next sync then tries again",
                    other = other.id,
                )),
            },
            [] => {
                self.sure_of_none(&record.id)?;
                self.sure_of_none(id)?;
                Err(format!(
                    "note_missing: {app} has this item as {id}, but no note has the line \"{line}\" of its request. Write {id} into its note as {field}; the next sync then ends this request"
                ))
            }
            several => Err(format!(
                "note_ambiguous: {app} has this item as {id}, and {notes} both have the line \"{line}\" of its request, so the ID was not written. Remove that line from the note that is not this item; the next sync then writes the ID",
                notes = joined(several.iter().map(|(rel, _)| rel.as_str())),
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
        let rel = match carriers.as_slice() {
            [(rel, _)] => rel.as_str(),
            [] => {
                self.sure_of_none(&record.id)?;
                record.task_path.as_str()
            }
            several => {
                return Err(format!(
                    "note_ambiguous: {} both have the line \"{line}\", so nothing was sent. Remove it from the note that is not this item; the next sync then tries again",
                    joined(several.iter().map(|(rel, _)| rel.as_str())),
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
        let Some(header) = strict_header(&found.raw) else {
            return Err(format!("note_unreadable: the header of {rel} is not valid YAML, so nothing was sent. Repair it; the next sync then tries again"));
        };
        if let Some(link) = link_in(record.op, &header) {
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
                .event(rel, &header, record.calendar_id.as_deref());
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
            if let Some(other) = self.unlinked_with_title(record, rel) {
                return Err(name_it(format!(
                    "both {rel} and {other} may be the note of this request"
                )));
            }
        }
        Ok(Decision::Send(Box::new(task_call(
            record, found, now, &header,
        ))))
    }

    /// Another note without an ID that still has the title of this request.
    fn unlinked_with_title(&self, record: &OutboxRecord, rel: &str) -> Option<&str> {
        let title = &record.payload.as_ref()?.title;
        self.notes()
            .headers
            .iter()
            .filter(|(path, header)| path != rel && link_in(record.op, header).is_none())
            .find(|(path, _)| {
                fs::read_to_string(self.work.join(path))
                    .is_ok_and(|raw| task_payload(&raw, path).title == *title)
            })
            .map(|(path, _)| path.as_str())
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
        if naming.is_empty() {
            if op.creates_remote() && !self.carriers(record).is_empty() {
                // Maru took the gone ID out of the note and stopped before it
                // cleared the record.
                let mut again = record.clone();
                again.google_task_id.clear();
                return self.never_sent(&again);
            }
            self.sure_of_none(id)?;
        }
        if op.is_calendar() {
            return self.linked_event(record, &naming);
        }
        if op == OutboxOp::Delete {
            return Ok(if naming.is_empty() {
                Decision::Send(Box::new(record.clone()))
            } else {
                Decision::Settle
            });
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
        let list_in =
            |found: &Found| link_in(op, &header_of(&found.raw)).and_then(|link| link.container);
        if op == OutboxOp::Upsert {
            let asked = |found: &Found| {
                let payload = task_payload(&found.raw, &found.rel);
                (payload.title, payload.due, list_in(found))
            };
            let first = asked(&notes[0]);
            if notes.iter().any(|found| asked(found) != first) {
                return Err(differ());
            }
        } else {
            let wanted = |found: &Found| match op {
                OutboxOp::Complete => found.status() == TaskStatus::Done,
                _ => !matches!(found.status(), TaskStatus::Done | TaskStatus::Cancelled),
            };
            let asking = notes.iter().filter(|found| wanted(found)).count();
            if asking == 0 {
                return Ok(Decision::Settle);
            }
            if asking < notes.len() {
                return Err(differ());
            }
        }
        let found = notes.into_iter().next().ok_or("note_missing")?;
        let header = header_of(&found.raw);
        let now = task_payload(&found.raw, &found.rel);
        Ok(Decision::Send(Box::new(task_call(
            record, found, now, &header,
        ))))
    }

    /// An update, a completion or a reopen of a task that no note names.
    fn unnamed_task(&self, record: &OutboxRecord) -> Result<Decision, String> {
        let id = record.google_task_id.as_str();
        let trashed = |(_, raw): &&(String, String)| {
            link_in(record.op, &header_of(raw)).is_some_and(|link| link.id == id)
        };
        let mut trash = self.notes().trash.iter().filter(trashed).peekable();
        if trash.peek().is_some() {
            let done = trash.any(|(_, raw)| {
                task_status_from_content(raw, TaskBucket::Active) == TaskStatus::Done
            });
            return Ok(if done && record.op == OutboxOp::Complete {
                Decision::Send(Box::new(record.clone()))
            } else {
                Decision::Settle
            });
        }
        // The person removed the link.
        if !record.task_path.is_empty()
            && fs::read_to_string(self.work.join(&record.task_path)).is_ok()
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
        if !naming.is_empty() {
            let rules = EventRules::load(self.work).map_err(settings_unreadable)?;
            for rel in naming {
                let header = header_of(&self.read(rel)?.raw);
                if let Some(event) = rules.event(rel, &header, record.calendar_id.as_deref()) {
                    wanted.push((*rel, event));
                }
            }
        }
        if record.op == OutboxOp::CalendarDelete {
            return Ok(if wanted.is_empty() {
                let mut call = record.clone();
                if let Some(rel) = naming.first() {
                    call.task_path = rel.to_string();
                }
                Decision::Send(Box::new(call))
            } else {
                Decision::Settle
            });
        }
        // The scan reads `tasks` first and skips the copy in `calendar`.
        if wanted.iter().any(|(rel, _)| rel.starts_with("tasks/")) {
            wanted.retain(|(rel, _)| rel.starts_with("tasks/"));
        }
        let Some((rel, (event, calendar))) = wanted.first() else {
            return Ok(Decision::Settle);
        };
        if wanted.iter().any(|(_, other)| *other != wanted[0].1) {
            return Err(format!(
                "note_ambiguous: {} name the same Google item {} and ask for different things, so nothing was sent. Remove the ID from the note that is not this item, then run the calendar sync again",
                joined(wanted.iter().map(|(rel, _)| *rel)),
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

fn task_call(
    record: &OutboxRecord,
    found: Found,
    now: UpsertPayload,
    header: &JsonValue,
) -> OutboxRecord {
    let mut call = record.clone();
    let list = crate::tasks::string_field(header, "googleTaskListId")
        .or_else(|| crate::tasks::string_field(header, "google_task_list_id"));
    call.task_path = found.rel;
    call.google_task_list_id = list.or(call.google_task_list_id);
    if call.op == OutboxOp::Upsert {
        call.payload = Some(now);
    }
    call
}
