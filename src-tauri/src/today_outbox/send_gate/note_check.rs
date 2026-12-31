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
pub(super) const NOT_SENT: &str = "nothing was sent";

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
        // A file of the outbox that cannot be read may be the insert of this note, or
        // the one that only the ID of a deleted event answers.
        let decided = decided.and_then(|decision| match &decision {
            Decision::Send(call, _)
                if call.op == OutboxOp::CalendarDelete
                    || call.op.creates_remote() && call.google_task_id.is_empty() =>
            {
                self.outbox(NOT_SENT).map(|_| decision)
            }
            Decision::Send(call, _) if self.already_sent(call) => Ok(Decision::Settle),
            _ => Ok(decision),
        });
        decided.unwrap_or_else(Decision::Hold)
    }

    /// Whether Google got the same completion or reopen from another row after this one
    /// was created, and nothing opposite may have reached it since: the task was
    /// completed, undone and completed again before a sync. In doubt it says no, because
    /// a second one changes nothing there. An opposite one that was never tried cannot
    /// have reached Google; every other one may have, also when it ended without a call.
    fn already_sent(&self, call: &OutboxRecord) -> bool {
        let opposite = match call.op {
            OutboxOp::Complete => OutboxOp::Reopen,
            OutboxOp::Reopen => OutboxOp::Complete,
            _ => return false,
        };
        // A file of the outbox that cannot be read may be the opposite one.
        if call.google_task_id.is_empty() || self.outbox(NOT_SENT).is_err() {
            return false;
        }
        let time = |at: &str| DateTime::parse_from_rfc3339(at).ok();
        let others = || {
            self.records
                .iter()
                .filter(|other| other.id != call.id && other.google_task_id == call.google_task_id)
        };
        let sent = others()
            .filter(|other| other.op == call.op && ended_with_a_call(other))
            .filter(|other| {
                let lists = [*other, call].map(|row| row.google_task_list_id.as_deref());
                sent_to(call.op, lists[0]) == sent_to(call.op, lists[1])
            })
            .filter_map(|other| time(&other.updated_at))
            .max();
        let before = |at: &str| time(at).is_some_and(|at| sent.is_some_and(|sent| at < sent));
        before(&call.created_at)
            && others()
                .filter(|other| other.op == opposite && !never_tried(other))
                .all(|other| before(&other.updated_at))
    }

    /// The whole outbox, also when the guard was asked about one record. `so` is what
    /// a file that cannot be read means for the request.
    pub(super) fn outbox(&self, so: &str) -> Result<&[OutboxRecord], String> {
        let records = self.outbox.get_or_init(|| all_records(self.work)).as_ref();
        let records = records.map(Vec::as_slice);
        records.map_err(|unread| outbox_unreadable(unread, so))
    }

    /// The notes whose header names this ID.
    pub(super) fn naming(&self, op: OutboxOp, id: &str) -> Vec<&Note> {
        self.notes().naming(op, id)
    }

    pub(super) fn sure_of_none(&self, needle: &str, so: &str) -> Result<(), String> {
        self.notes().sure_of_none(needle, so)
    }

    /// The note that answers an unknown insert, with the ID it names. Only the line
    /// of the request says so; a name or a title never does. The error is why that is
    /// not clear.
    pub(super) fn answer(&self, record: &OutboxRecord) -> Result<Option<(&Note, Link)>, String> {
        let so = "Maru cannot say which item that request made";
        let Some(note) = self.carrier(record, so)? else {
            return Ok(None);
        };
        let Some(link) = note.link(record.op) else {
            return Ok(None);
        };
        self.no_other_got(record, note, &link.id, so)?;
        Ok(Some((note, link)))
    }

    /// An error when another insert got the item that this note names, so that the
    /// line of the unknown `insert` in it says nothing about that item.
    fn no_other_got(
        &self,
        insert: &OutboxRecord,
        note: &Note,
        item: &str,
        so: &str,
    ) -> Result<(), String> {
        let got = |other: &&OutboxRecord| {
            other.op == insert.op && link_pending(other) && other.google_task_id == item
        };
        // The guard may know only one record, and its reading of the outbox can be
        // older than the records it knows.
        let known = |id: &str| self.records.iter().find(|own| own.id == id);
        let stored = self.outbox(so)?.iter();
        let mut newest = stored.map(|other| known(&other.id).unwrap_or(other));
        let Some(other) = newest.find(got) else {
            return Ok(());
        };
        Err(format!(
            "note_ambiguous: {rel} has the line \"{key}: {id}\", but its ID {item} is the one that the request {other} got, so {so}. Remove that line if the note is not the item of that line, or correct {field}; the next sync then tries again",
            rel = note.rel,
            key = request_key(insert.op),
            id = insert.id,
            other = other.id,
            field = target(insert.op).1,
        ))
    }

    /// Why the list or calendar of an item is not `stored`, although its note names
    /// none and no line in it says so: an open insert into another one may have made
    /// it. The name of the note is enough to hold a request, never to settle or to
    /// send one. `so` is what that means for the request.
    pub(super) fn made_elsewhere(
        &self,
        op: OutboxOp,
        id: &str,
        note: &Note,
        stored: Option<&str>,
        so: &str,
    ) -> Option<String> {
        let link = note.link(op).filter(|link| link.id == id)?;
        if link.container.is_some() {
            return None;
        }
        let stored = sent_to(op, stored);
        let may_have = |insert: &&OutboxRecord| {
            let container = sent_to(op, container_of(insert).0.as_deref());
            insert.op.is_calendar() == op.is_calendar()
                && unresolved_insert(insert)
                && container.is_some()
                && container != stored
                && if insert.google_task_id.is_empty() {
                    note.names().any(|name| may_be_its_note(insert, name))
                        && self.carriers(insert).is_empty()
                } else {
                    insert.google_task_id == id
                }
        };
        let insert = self.records.iter().find(may_have)?;
        let (container, field) = container_of(insert);
        Some(format!(
            "container_unknown: {rel} names no {field}, and the open request {request} into {container} may have made its item {id}, so {so}. Write the {field} of the item into the note, and the line \"{key}: {request}\" if that request made it; the next sync then tries again",
            rel = note.rel,
            request = insert.id,
            container = sent_to(op, container.as_deref()).unwrap_or_default(),
            key = request_key(insert.op),
        ))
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
    /// right one: it waits for the new ID.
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
        // Once Google refused this insert, only its line leads to the note: another
        // item or a copy may be at any path since.
        let found = match &record.sent_from {
            Some(_) => carrier,
            None => carrier.or_else(|| live.find(|note| note.has_name(&record.task_path))),
        };
        let Some(found) = found else {
            if record.op.is_calendar() {
                // The next scan plans the event of a note that moved.
                return Ok(Decision::Settle);
            }
            return Err(name_it(match &record.sent_from {
                Some(path) => format!(
                    "Google refused this request, which was sent from \"{path}\", and no note has its line now"
                ),
                None => format!("no note is at \"{}\"", record.task_path),
            }));
        };
        let rel = found.rel.as_str();
        if let Some(cause) = &found.fault {
            return Err(format!("note_unreadable: Maru cannot read {rel} ({cause}), so nothing was sent. Check the note and its permissions; the next sync then tries again"));
        }
        if let Some(link) = found.link(record.op) {
            if record.op.is_calendar() {
                return Ok(Decision::Settle);
            }
            // This request did not make the item, so its own list says nothing about the
            // item. A note without a list stands for the default one. An older version
            // took the ID out of an update, and the list of that one is right.
            let own = record.google_task_list_id.as_deref();
            let own = own.filter(|own| *own != DEFAULT_TASK_LIST);
            let was_update = record.last_error.as_deref();
            let was_update = was_update.is_some_and(|err| err.starts_with(UPSERT_RECREATING));
            let unknown = link.container.is_none()
                && request_in(record.op, &found.header).is_none()
                && !was_update;
            if let Some(own) = own.filter(|_| unknown) {
                return Err(format!(
                    "container_unknown: {rel} has the task {id} but names no list, and this older request is for the list {own}, so Maru cannot say which list has the task and nothing was sent. Write the googleTaskListId of the task into the note (@default for the default list); the next sync then tries again",
                    id = link.id,
                ));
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
        let queued = record.payload.as_ref();
        if !named && queued.is_none_or(|payload| payload.title != now.title) {
            return Err(name_it(format!(
                "{rel} has another title than this request"
            )));
        }
        let call = task_call(record, found, now);
        Ok(Decision::Send(Box::new(call), found.raw.clone()))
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
            if note.link(op).is_none() {
                let (app, field) = target(op);
                return Err(format!(
                    "note_unlinked: {rel} has the line \"{key}: {request}\" of this request but not {id}, the {app} item that it updates, so nothing was sent. If the note is that item, write {id} into it as {field}; if not, remove that line. The next sync then tries again",
                    rel = note.rel,
                    key = request_key(op),
                    request = record.id,
                ));
            }
            // The note has another event by now, and only one note may say so.
            self.carrier(record, NOT_SENT)?;
            return Ok(Decision::Settle);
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
            lists.dedup_by(|a, b| sent_to(op, a.as_deref()) == sent_to(op, b.as_deref()));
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
        // An open insert says which one it is, so none may be missing below.
        self.outbox(NOT_SENT)?;
        let own = || {
            let item = &record.google_task_id;
            let made = self.made_elsewhere(record.op, item, note, stored.as_deref(), NOT_SENT);
            made.map_or_else(|| Ok(stored.clone()), Err)
        };
        let Some(id) = request_in(record.op, &note.header) else {
            return own();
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
                    self.no_other_got(insert, note, &record.google_task_id, NOT_SENT)?;
                }
                return Ok(container_of(insert).0.clone());
            }
            _ if !record.op.creates_remote() && stored.is_some() => return own(),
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

    /// An error when this note answers an event insert with an unknown result, or may be
    /// the one of an open insert into another calendar. The delete takes the ID out of the
    /// note, and only that ID says what the insert made. `so` is what that means for the
    /// delete.
    pub(super) fn answers_no_insert(
        &self,
        record: &OutboxRecord,
        note: &Note,
        so: &str,
    ) -> Result<(), String> {
        let waits = |insert: &&OutboxRecord| {
            insert.op.is_calendar()
                && insert.status != OutboxStatus::Synced
                && insert_unconfirmed(insert)
                && note.has_line_of(insert)
        };
        let Some(insert) = self.records.iter().find(waits) else {
            let (id, calendar) = (&record.google_task_id, record.calendar_id.as_deref());
            let made = self.made_elsewhere(record.op, id, note, calendar, so);
            return made.map_or(Ok(()), Err);
        };
        let all = self.notes().all.iter().chain(&self.trash().all);
        let with_line: Vec<_> = all.filter(|note| note.has_line_of(insert)).collect();
        let next = if with_line.len() > 1 {
            "Remove that line from every note that is not this event; the next sync then tries again"
        } else {
            "The next sync ends that request first, or says what it needs"
        };
        Err(format!(
            "insert_waits: the line \"{key}: {id}\" of a request with an unknown result is in {notes}, and only {event} in {rel} says which event it made, so {so}. {next}",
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
                    let so = "the event was not deleted and nothing was sent";
                    self.answers_no_insert(record, note, so)?;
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
