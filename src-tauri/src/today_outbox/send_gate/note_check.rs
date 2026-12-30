//! Which note a queued request belongs to, and whether that note still asks for
//! it (#790). A path never identifies a note by itself.

use super::*;
use crate::calendar_sync::EventRules;
use crate::tasks::{
    bucket_from_task_path, resolve_tasks_root, task_status_from_content, TaskBucket, TaskStatus,
};
use crate::web_actions::task_payload;

pub(in crate::today_outbox) enum Decision {
    /// Send this request. It has the note and the values of now; the stored
    /// record keeps what was queued. The text is that of the note that was judged,
    /// empty when no live note decides.
    Send(Box<OutboxRecord>, String),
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
    task_status_from_content(raw, bucket_of(work, rel).unwrap_or(TaskBucket::Active))
}

fn bucket_of(work: &Path, rel: &str) -> Option<TaskBucket> {
    let root = crate::maru_dir::configured_tasks_root(work);
    let root = resolve_tasks_root(work, root.as_deref().unwrap_or("tasks")).ok()?;
    bucket_from_task_path(&root, &work.join(rel)).ok()
}

/// What a search before a call says when it could not read every note.
const NOT_SENT: &str = "nothing was sent";

/// What it says after the call, when an ID waits for its note.
pub(super) const NOT_CLEAR: &str = "Maru cannot say which note it is";

/// The one note of an item. Several hold the request, also when they agree: Maru
/// cannot say which of them is the item.
pub(super) fn one<'n>(id: &str, naming: &[&'n Note], so: &str) -> Result<Option<&'n Note>, String> {
    if naming.len() > 1 {
        return Err(format!(
            "note_ambiguous: {} name the same Google item {id}, so {so}. Remove the ID from every note that is not this item; the next sync then tries again",
            names_of(naming),
        ));
    }
    Ok(naming.first().copied())
}

impl InsertGuard<'_> {
    pub(in crate::today_outbox) fn decide(&self, record: &OutboxRecord) -> Decision {
        let decided = if insert_unconfirmed(record) {
            match self.answer(record) {
                Ok(Some(_)) => Ok(Decision::Settle),
                Ok(None) => Err(held_reason(record)),
                Err(detail) => Err(format!("{}\n{detail}", held_reason(record))),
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
            Decision::Send(call, raw)
                if call.op.creates_remote() && call.google_task_id.is_empty() =>
            {
                replaces_in_place(record, call, &header_of(raw))?;
                self.gone_id_is_out(record)?;
                let read = || all_records(self.work).map(|_| ());
                self.outbox.get_or_init(read).clone().map(|()| decision)
            }
            _ => Ok(decision),
        });
        decided.unwrap_or_else(Decision::Hold)
    }

    /// A gone item is made again only when no note has its ID: a copy that came back
    /// may be the note of this item, and would get an item of its own.
    fn gone_id_is_out(&self, record: &OutboxRecord) -> Result<(), String> {
        let Some(gone) = &record.gone_item else {
            return Ok(());
        };
        let naming = self.naming(record.op, gone);
        if !naming.is_empty() {
            return Err(self.came_back(record, gone, &naming));
        }
        self.sure_of_none(gone, NOT_SENT)
    }

    /// Why nothing is sent while notes name the gone item that `insert` replaces.
    fn came_back(&self, insert: &OutboxRecord, gone: &str, naming: &[&Note]) -> String {
        let (app, field) = target(insert.op);
        let line = format!("{}: {}", request_key(insert.op), insert.id);
        let carriers = self.carriers(insert);
        let named = names_of(naming);
        let new = insert.google_task_id.as_str();
        if carriers.is_empty() && !new.is_empty() && new != gone {
            return format!(
                "note_ambiguous: {app} no longer has {gone}, which {named} names, and the request {} has already made {new} in its place, so nothing was sent. If {named} is the note of this item, write {new} into it as {field} in place of {gone}; if not, remove {field} from it. The next sync then tries again",
                insert.id,
            );
        }
        let waiting = if carriers.is_empty() {
            insert.task_path.clone()
        } else {
            names_of(&carriers)
        };
        format!(
            "note_ambiguous: {app} no longer has {gone}, and {waiting} waits for the item that replaces it, but {named} names {gone}, so nothing was sent. Remove {field} from {named}; if that is the note of this item, also move the line \"{line}\" into it. The next sync then tries again"
        )
    }

    /// The notes whose header names this ID.
    pub(super) fn naming(&self, op: OutboxOp, id: &str) -> Vec<&Note> {
        self.notes().naming(op, id)
    }

    pub(super) fn sure_of_none(&self, needle: &str, so: &str) -> Result<(), String> {
        self.notes().sure_of_none(needle, so)
    }

    /// The note that answers an unknown insert, with the ID it names: the one with
    /// its line, else the only one it may be. The error is why that is not clear.
    pub(super) fn answer(&self, record: &OutboxRecord) -> Result<Option<(&Note, Link)>, String> {
        let so = "Maru cannot say which item this request made";
        let note = match self.carrier(record, so)? {
            Some(note) => note,
            None => {
                // The line of another request without its ID does not say which
                // request made the item of the note.
                let of_another = |note: &Note| {
                    request_in(record.op, &note.header).is_some() && note.link(record.op).is_some()
                };
                let mut mine = self.notes().all.iter().filter(|note| {
                    note.names().any(|name| may_be_its_note(record, name)) && !of_another(note)
                });
                let Some(note) = mine.next() else {
                    return Ok(None);
                };
                let others: Vec<_> = mine.collect();
                if !others.is_empty() {
                    return Err(format!(
                        "note_ambiguous: {} and {} may be the note of this request, so {so}. Write the line \"{}: {}\" into the one with its item; the next sync then tries again",
                        note.rel,
                        names_of(&others),
                        request_key(record.op),
                        record.id,
                    ));
                }
                let unlisted = |link: Link| link.container.is_none();
                // Its list or calendar would be written into this note, which may
                // be another one at the same path or with the same file name.
                if container_of(record).0.is_some()
                    && note.link(record.op).is_some_and(unlisted)
                    && !self.has_title_of(record, note)
                {
                    return Err(format!(
                        "note_ambiguous: {} may be the note of this request but does not have its title, so {so}. If it is that note, write the line \"{}: {}\" into it; the next sync then tries again",
                        note.rel,
                        request_key(record.op),
                        record.id,
                    ));
                }
                note
            }
        };
        // The ID that this insert replaces says nothing about the item it made.
        let replaced = |link: &Link| {
            record.gone_item.as_ref() == Some(&link.id)
                && (link.container.is_none() || link.container == *container_of(record).0)
        };
        let link = note.link(record.op).filter(|link| !replaced(link));
        Ok(link.map(|link| (note, link)))
    }

    /// The note still has the title that this request was queued with.
    fn has_title_of(&self, record: &OutboxRecord, note: &Note) -> bool {
        if let Some(payload) = &record.payload {
            return task_payload(&note.raw, &note.rel).title == payload.title;
        }
        let event = note.scanned_as.as_ref().and_then(|rel| {
            let rules = EventRules::load(self.work).ok()?;
            rules.event(rel, &note.header, record.calendar_id.as_deref())
        });
        let queued = record.calendar.as_ref();
        queued.is_some_and(|queued| event.is_some_and(|(now, _)| now.summary == queued.summary))
    }

    /// Google has the item; its ID is not in a note yet. No call is needed.
    fn owed(&self, record: &OutboxRecord) -> Result<Decision, String> {
        let id = &record.google_task_id;
        if !self.with_id(record)?.is_empty() {
            // Records from older versions may still have an update to send.
            return match record.link_pending {
                Some(true) => {
                    self.carrier(record, NOT_CLEAR)?;
                    Ok(Decision::Settle)
                }
                _ => self.linked(record),
            };
        }
        if record.link_pending.is_none() {
            // An older version stored the same error for an update.
            self.sure_of_none(id, NOT_SENT)?;
        }
        self.note_with_line(record).map(|_| Decision::WriteBack)
    }

    /// The notes with the ID of this record. Another note with its line may be the
    /// right one: it waits for the new ID, or for the item that replaces a gone one.
    pub(super) fn with_id(&self, record: &OutboxRecord) -> Result<Vec<&Note>, String> {
        let id = &record.google_task_id;
        let naming = self.naming(record.op, id);
        if naming.is_empty() {
            return Ok(naming);
        }
        one_id_each(record.op, &naming)?;
        let mut others = self.carriers(record);
        others.retain(|note| !naming.iter().any(|named| std::ptr::eq(*named, *note)));
        if others.is_empty() {
            return Ok(naming);
        }
        let (app, field) = target(record.op);
        Err(format!(
            "note_ambiguous: {named} has {id}, the ID that {app} gave this item, but {others} has the line \"{key}: {request}\" of its request, so Maru cannot say which note it is. Remove {field} or that line from the note that is not this item; the next sync then tries again",
            named = names_of(&naming),
            others = names_of(&others),
            key = request_key(record.op),
            request = record.id,
        ))
    }

    /// The one note with the line of an insert whose ID no note has.
    pub(super) fn note_with_line(&self, record: &OutboxRecord) -> Result<&Note, String> {
        let id = &record.google_task_id;
        let (app, field) = target(record.op);
        let line = format!("{}: {}", request_key(record.op), record.id);
        let so = format!("{id}, the ID that {app} gave this item, is not in a note yet");
        let Some(note) = self.carrier(record, &so)? else {
            self.sure_of_none(id, &so)?;
            return Err(format!(
                "note_missing: {app} has this item as {id}, but no note has the line \"{line}\" of its request. Write {id} into its note as {field}; the next sync then ends this request"
            ));
        };
        match note.link(record.op) {
            None => Ok(note),
            Some(other) => Err(format!(
                "note_relinked: {rel} sent this item, which {app} has as {id}, but the note names {other}. Write the right ID into the note as {field}, or remove the line \"{line}\" from it and {id} from {app}; the next sync then tries again",
                rel = note.rel,
                other = other.id,
            )),
        }
    }

    /// An insert that Google has not seen.
    fn never_sent(&self, record: &OutboxRecord) -> Result<Decision, String> {
        let line = format!("{}: {}", request_key(record.op), record.id);
        let name_it = |cause: String| {
            format!("note_unclear: {cause}, so nothing was sent. Add the line \"{line}\" to the header of the note this request belongs to; the next sync then sends it. If no note needs it, remove {file}", file = self.file_of(record))
        };
        let carrier = self.carrier(record, NOT_SENT)?;
        let mut live = self.notes().all.iter();
        let found = carrier.or_else(|| live.find(|note| note.has_name(&record.task_path)));
        let Some(found) = found else {
            if record.op.is_calendar() {
                // The next scan plans the event of a note that moved.
                return Ok(Decision::Settle);
            }
            return Err(name_it(format!("no note is at \"{}\"", record.task_path)));
        };
        let rel = found.rel.as_str();
        if let Some(cause) = &found.fault {
            return Err(format!("note_unreadable: Maru cannot read {rel} ({cause}), so nothing was sent. Check the note and its permissions; the next sync then tries again"));
        }
        if let Some(link) = found.link(record.op) {
            if record.op.is_calendar() {
                return Ok(Decision::Settle);
            }
            let mut update = record.clone();
            update.google_task_id = link.id;
            return self.linked(&update);
        }
        named_container(record.op, found)?;
        let own = Some(record.id.as_str());
        if let Some(reason) = self.blocker(record.op, found.path_for(record.op), own) {
            return Err(reason);
        }
        let named = carrier.is_some();
        if record.op.is_calendar() {
            let Some(rel) = &found.scanned_as else {
                return Ok(Decision::Settle);
            };
            let wanted = EventRules::load(self.work)
                .map_err(settings_unreadable)?
                .event(rel, &found.header, record.calendar_id.as_deref());
            return Ok(match wanted {
                Some((event, calendar)) if named || record.calendar.as_ref() == Some(&event) => {
                    let mut call = record.clone();
                    call.task_path = rel.clone();
                    call.calendar = Some(event);
                    call.calendar_id = calendar.or(call.calendar_id);
                    Decision::Send(Box::new(call), found.raw.clone())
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
            // A newer request for this path shows that the note was renamed, once
            // the change that queued it is known to have happened. One that has an
            // item, or its line in another note, is not about this note.
            let newer = self.records.iter().filter(|other| {
                other.id != record.id
                    && other.op == OutboxOp::Upsert
                    && other.google_task_id.is_empty()
                    && other.task_path == record.task_path
                    && other.status != OutboxStatus::Synced
                    && is_newer(other, record)
                    && queued(other)
                    && crate::web_actions::receipt_intent::pending(self.work, other) == Ok(false)
            });
            let mut renamed = false;
            for other in newer {
                let line = self.carrier(other, NOT_SENT)?;
                renamed |= line.is_none_or(|note| std::ptr::eq(note, found));
            }
            if !renamed {
                return Err(name_it(format!(
                    "{rel} has another title than this request"
                )));
            }
            if let Some(other) = self.unlinked_with_title(record, found)? {
                return Err(name_it(format!(
                    "both {rel} and {other} may be the note of this request"
                )));
            }
        }
        let call = task_call(record, found, now);
        Ok(Decision::Send(Box::new(call), found.raw.clone()))
    }

    /// Another note without an ID that still has the title of this request.
    fn unlinked_with_title(
        &self,
        record: &OutboxRecord,
        found: &Note,
    ) -> Result<Option<&str>, String> {
        let Some(payload) = &record.payload else {
            return Ok(None);
        };
        self.sure_of_none(&payload.title, NOT_SENT)?;
        let same = self.notes().all.iter().find(|note| {
            note.rel != found.rel
                && note.link(record.op).is_none()
                && task_payload(&note.raw, &note.rel).title == payload.title
        });
        Ok(same.map(|note| note.rel.as_str()))
    }

    pub(super) fn file_of(&self, record: &OutboxRecord) -> String {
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
        let naming = self.with_id(record)?;
        // One note is not all of them: the unread one may ask for something else.
        self.sure_of_none(id, NOT_SENT)?;
        if !naming.is_empty() && op.creates_remote() {
            // Another open request makes this gone item again, or has made it and did
            // not end yet. After one more answer that it is gone, this note would get
            // a new item too.
            let replaces = |other: &&OutboxRecord| {
                other.id != record.id
                    && other.status != OutboxStatus::Synced
                    && other.op == op
                    && other.gone_item.as_deref() == Some(id)
                    && (other.google_task_id != id || !self.carriers(other).is_empty())
            };
            if let Some(insert) = self.records.iter().find(replaces) {
                return Err(self.came_back(insert, id, &naming));
            }
            // The line may also be in a deleted or an unread note.
            self.carrier(record, NOT_SENT)?;
        }
        let carriers = self.carriers(record);
        if naming.is_empty() && op.creates_remote() && !carriers.is_empty() {
            let link = |note: &&Note| Some((note.rel.clone(), note.link(op)?.id));
            let other = carriers.iter().find_map(link);
            if let Some((rel, other)) = other.filter(|_| !op.is_calendar()) {
                let field = target(op).1;
                return Err(format!(
                    "note_relinked: {rel} has the line \"{key}: {request}\" of this request for {id}, but names {other}, so nothing was sent. If {other} is right, remove that line; if not, write {id} into the note as {field}. The next sync then tries again",
                    key = request_key(op),
                    request = record.id,
                ));
            }
            let note = carriers[0];
            if note.link(op).is_none() && record.gone_item.as_deref() != Some(id) {
                let (app, field) = target(op);
                return Err(format!(
                    "note_unlinked: {rel} has the line \"{key}: {request}\" of this request but not {id}, the {app} item that it updates, so nothing was sent. If the note is that item, write {id} into it as {field}; if not, remove that line. The next sync then tries again",
                    rel = note.rel,
                    key = request_key(op),
                    request = record.id,
                ));
            }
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
            let trashed = self.trashed(id)?;
            let mut lists = Vec::new();
            for note in &trashed {
                lists.push(self.container(record, note)?);
            }
            lists.dedup();
            if lists.len() > 1 {
                return Err(format!(
                    "note_ambiguous: {} name the same Google item {id} in different lists, so nothing was sent. Correct the googleTaskListId or remove the ID from the note that is not this item; the next sync then tries again",
                    names_of(&trashed),
                ));
            }
            let mut call = record.clone();
            call.google_task_list_id = lists.pop().unwrap_or(call.google_task_list_id);
            return Ok(Decision::Send(Box::new(call), String::new()));
        }
        let Some(note) = one(id, &naming, NOT_SENT)? else {
            return self.unnamed_task(record);
        };
        if op != OutboxOp::Upsert {
            let asks = match self.status_in_tasks(note)? {
                TaskStatus::Done => op == OutboxOp::Complete,
                TaskStatus::Cancelled => false,
                _ => op == OutboxOp::Reopen,
            };
            if !asks {
                return Ok(Decision::Settle);
            }
        }
        let mut call = task_call(record, note, task_payload(&note.raw, &note.rel));
        call.google_task_list_id = self.container(record, note)?;
        Ok(Decision::Send(Box::new(call), note.raw.clone()))
    }

    /// The list or calendar of an item for a note that has its ID: the one it
    /// names, else the one of the request that made the item, while the note still
    /// has its line, else the one of this request. An update stores the default one
    /// when its note names none, so that one alone proves nothing.
    fn container(&self, record: &OutboxRecord, note: &Note) -> Result<Option<String>, String> {
        let (stored, field) = container_of(record);
        if let Some(named) = named_container(record.op, note)? {
            return Ok(Some(named));
        }
        let Some(id) = request_in(record.op, &note.header) else {
            return Ok(stored.clone());
        };
        let line = format!("{}: {id}", request_key(record.op));
        // Without an ID, only an insert that Google may have carried out can have
        // made this item. One that was never sent or was refused made nothing.
        let made_none = |insert: &OutboxRecord| {
            !insert.op.creates_remote()
                || insert.google_task_id.is_empty() && !insert_unconfirmed(insert)
        };
        let cause = match self.records.iter().find(|other| other.id == id) {
            // The line of a request that made another item says nothing about this one.
            Some(insert)
                if !made_none(insert)
                    && insert.op.is_calendar() == record.op.is_calendar()
                    && [&String::new(), &record.google_task_id]
                        .contains(&&insert.google_task_id) =>
            {
                if insert.google_task_id.is_empty() {
                    self.only_line(insert, note)?;
                }
                return Ok(container_of(insert).0.clone());
            }
            _ if !record.op.creates_remote() && stored.is_some() => return Ok(stored.clone()),
            Some(insert) if made_none(insert) => format!(
                "its line \"{line}\" belongs to a request that made no item, so nothing was sent. Remove that line or write"
            ),
            Some(insert) => format!(
                "its line \"{line}\" belongs to the item {}, not to {}, so nothing was sent. Remove that line or write",
                insert.google_task_id, record.google_task_id,
            ),
            None => format!(
                "Maru cannot read the request \"{line}\" that made this item, so nothing was sent. Write"
            ),
        };
        Err(format!(
            "container_unknown: {rel} names no {field}, and {cause} the {field} of the item into the note; the next sync then tries again",
            rel = note.rel,
        ))
    }

    /// An error when the line of this unknown insert may also be in another note than
    /// `note`, live or deleted. Only its place says which item the insert made.
    fn only_line(&self, insert: &OutboxRecord, note: &Note) -> Result<(), String> {
        let all = self.notes().all.iter().chain(&self.trash().all);
        let with_line: Vec<_> = all.filter(|note| note.has_line_of(insert)).collect();
        if with_line.len() > 1 {
            return Err(format!(
                "note_ambiguous: {notes} have the line \"{key}: {id}\", so Maru cannot say which item that request made and {NOT_SENT}. Remove it from every note that is not this item, or write the {field} of the item into {rel}; the next sync then tries again",
                notes = names_of(&with_line),
                key = request_key(insert.op),
                id = insert.id,
                field = container_of(insert).1,
                rel = note.rel,
            ));
        }
        self.sure_of_none(&insert.id, NOT_SENT)?;
        self.trash().sure_of_none(&insert.id, NOT_SENT)
    }

    /// An error when this note answers an event insert with an unknown result. The delete
    /// takes the ID out of the note, and only that ID says what the insert made.
    fn answers_no_insert(&self, record: &OutboxRecord, note: &Note) -> Result<(), String> {
        let waits = |insert: &&OutboxRecord| {
            insert.op.is_calendar()
                && insert.status != OutboxStatus::Synced
                && insert_unconfirmed(insert)
                && note.has_line_of(insert)
        };
        let Some(insert) = self.records.iter().find(waits) else {
            return Ok(());
        };
        let all = self.notes().all.iter().chain(&self.trash().all);
        let with_line: Vec<_> = all.filter(|note| note.has_line_of(insert)).collect();
        let next = if with_line.len() > 1 {
            "Remove that line from every note that is not this event; the next sync then tries again"
        } else {
            "The next sync ends that request first, or says what it needs"
        };
        Err(format!(
            "insert_waits: the line \"{key}: {id}\" of a request with an unknown result is in {notes}, and only {event} in {rel} says which event it made, so the event was not deleted and nothing was sent. {next}",
            key = request_key(insert.op),
            id = insert.id,
            notes = names_of(&with_line),
            event = record.google_task_id,
            rel = note.rel,
        ))
    }

    /// The status of a task note. One without its own has that of its folder, which
    /// is not clear when Tasks shows it in several.
    fn status_in_tasks(&self, note: &Note) -> Result<TaskStatus, String> {
        let listed = note.names().filter(|name| !note.is_link(name));
        let shown = listed.filter_map(|name| {
            let bucket = bucket_of(self.work, name)?;
            Some((name, task_status_from_content(&note.raw, bucket)))
        });
        let shown: Vec<_> = shown.collect();
        let Some((first, status)) = shown.first() else {
            return Ok(status_of(self.work, &note.rel, &note.raw));
        };
        match shown.iter().find(|(_, other)| other != status) {
            None => Ok(*status),
            Some((other, _)) => Err(format!(
                "note_ambiguous: {first} and {other} are the same note, and it has no status while its folders stand for different ones, so nothing was sent. Write its status into the note; the next sync then tries again"
            )),
        }
    }

    /// The deleted task notes that name this ID.
    fn trashed(&self, id: &str) -> Result<Vec<&Note>, String> {
        self.trash().sure_of_none(id, NOT_SENT)?;
        let naming = self.trash().naming(OutboxOp::Upsert, id);
        one_id_each(OutboxOp::Upsert, &naming)?;
        Ok(naming)
    }

    /// An update, a completion or a reopen of a task that no note names.
    fn unnamed_task(&self, record: &OutboxRecord) -> Result<Decision, String> {
        let id = record.google_task_id.as_str();
        let trashed = self.trashed(id)?;
        if record.op == OutboxOp::Complete {
            if let Some(note) = one(id, &trashed, NOT_SENT)? {
                // The trash keeps no bucket; the request has the folder of the note.
                if status_of(self.work, &record.task_path, &note.raw) != TaskStatus::Done {
                    return Ok(Decision::Settle);
                }
                let mut call = record.clone();
                call.google_task_list_id = self.container(record, note)?;
                return Ok(Decision::Send(Box::new(call), String::new()));
            }
        }
        // The person deleted the note or removed the link.
        let mut live = self.notes().all.iter();
        if !trashed.is_empty() || live.any(|note| note.has_name(&record.task_path)) {
            return Ok(Decision::Settle);
        }
        let (app, field) = target(record.op);
        Err(format!(
            "note_missing: no note names {id}, the {app} item of this request, so nothing was sent. Write {id} into its note as {field}, or remove {file} to drop the request; the next sync then tries again",
            file = self.file_of(record),
        ))
    }

    fn linked_event(&self, record: &OutboxRecord, naming: &[&Note]) -> Result<Decision, String> {
        let deletes = record.op == OutboxOp::CalendarDelete;
        let note = one(&record.google_task_id, naming, NOT_SENT)?;
        // Also for a note that the scan ignores: its event is deleted.
        let named = note.map(|note| named_container(record.op, note));
        let named = named.transpose()?.flatten();
        let mut wanted = None;
        if let Some((note, rel)) = note.and_then(|note| Some((note, note.scanned_as.as_ref()?))) {
            // The calendar of a delete is the one that has the event, and the rules
            // decide about a calendar that the note names itself.
            let queued = if deletes || named.is_some() {
                record.calendar_id.clone()
            } else {
                self.container(record, note)?
            };
            wanted = EventRules::load(self.work)
                .map_err(settings_unreadable)?
                .event(rel, &note.header, queued.as_deref());
        }
        let mut call = record.clone();
        if let Some(note) = note {
            call.task_path = note.path_for(record.op).to_string();
        }
        let raw = note.map(|note| note.raw.clone()).unwrap_or_default();
        match wanted {
            Some((event, calendar)) if !deletes => {
                call.calendar = Some(event);
                call.calendar_id = calendar.or(call.calendar_id);
            }
            None if deletes => {
                if let Some(note) = note {
                    self.answers_no_insert(record, note)?;
                }
                let calendar = record.calendar_id.as_deref().unwrap_or_default();
                if crate::calendar_sync::calendar_read_only(self.work, calendar)
                    .map_err(settings_unreadable)?
                {
                    return Err(format!(
                        "calendar_read_only: the settings list the calendar {calendar} as read_only, so its event {} was not deleted and nothing was sent. Move that calendar back to `calendars` in workspace.config.yaml; the next sync then deletes the event",
                        record.google_task_id,
                    ));
                }
            }
            _ => return Ok(Decision::Settle),
        }
        Ok(Decision::Send(Box::new(call), raw))
    }
}

/// `other` was not queued before `record`, whatever offset each time has. A time
/// that cannot be read proves nothing.
fn is_newer(other: &OutboxRecord, record: &OutboxRecord) -> bool {
    let at = |record: &OutboxRecord| DateTime::parse_from_rfc3339(&record.created_at).ok();
    at(other)
        .zip(at(record))
        .is_some_and(|(other, record)| other >= record)
}

/// The insert that replaces a gone item goes to the list or calendar that Google
/// answered for, while the note names it. In another one the item may still exist.
fn replaces_in_place(
    record: &OutboxRecord,
    call: &OutboxRecord,
    header: &JsonValue,
) -> Result<(), String> {
    let Some(gone) = &record.gone_item else {
        return Ok(());
    };
    let ((first, field), (now, _)) = (container_of(record), container_of(call));
    let [_, keys] = link_keys(record.op);
    let named = keys
        .iter()
        .any(|key| crate::tasks::string_field(header, key).is_some());
    if named && first == now {
        return Ok(());
    }
    let (app, id_field) = target(record.op);
    let first = first.as_deref().unwrap_or_default();
    let names = if named {
        format!("names {}", now.as_deref().unwrap_or_default())
    } else {
        format!("names no {field}")
    };
    Err(format!(
        "container_changed: {app} has no {gone} in {first}, but {rel} {names} by now, so it may still be somewhere else and nothing was sent. If you find it, write {gone} into the note as {id_field}, with its {field}; if it is gone, write {first} into the note as {field}. The next sync then tries again",
        rel = call.task_path,
    ))
}

fn settings_unreadable(err: String) -> String {
    format!("settings_unreadable: Maru cannot read the calendar settings ({err}), so nothing was sent. Repair workspace.config.yaml; the next sync then tries again")
}

fn task_call(record: &OutboxRecord, found: &Note, now: UpsertPayload) -> OutboxRecord {
    let mut call = record.clone();
    let list = crate::tasks::string_field(&found.header, "googleTaskListId")
        .or_else(|| crate::tasks::string_field(&found.header, "google_task_list_id"));
    call.task_path = found.rel.clone();
    call.google_task_list_id = list.or(call.google_task_list_id);
    if call.op == OutboxOp::Upsert {
        call.payload = Some(now);
    }
    call
}
