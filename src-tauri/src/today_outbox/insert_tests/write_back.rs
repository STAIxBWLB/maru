//! What a run writes into the note after an answer from Google, and what it
//! makes of the requests that older versions stored (#790).

use super::note_check::{event, held, sent, settled, task, CONFIG, OK, PATH};
use super::*;

const GONE: &str = "case \"$*\" in *patch*) echo '{\"error\":{\"code\":404,\"message\":\"Not Found\"}}'; exit 1;; esac\necho '{\"id\":\"g-new\"}'\n";

impl Fixture {
    pub(super) fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.work().join(rel)).unwrap()
    }

    /// Stores a changed request, as an earlier run or version left it.
    pub(super) fn stored(
        &self,
        mut record: OutboxRecord,
        change: impl Fn(&mut OutboxRecord),
    ) -> OutboxRecord {
        change(&mut record);
        write_record(self.work(), &record).unwrap();
        record
    }

    /// An insert that Google answered with `g-9` and whose ID is in no note.
    pub(super) fn owed(&self) -> OutboxRecord {
        self.stored(self.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.google_task_id = "g-9".to_string();
            record.link_pending = Some(true);
            record.status = OutboxStatus::RetryNeeded;
            record.last_error = Some("write_back_failed: disk full".to_string());
        })
    }

    /// An update whose item is gone from list-7, as Google said.
    pub(super) fn gone(&self, id: &str) -> OutboxRecord {
        self.stored(self.queue(OutboxOp::Upsert, PATH, id), |record| {
            record.gone_item = Some(id.to_string());
        })
    }

    pub(super) fn with_line(&self, record: &OutboxRecord, extra: &str) -> String {
        let line = format!("googleTaskInsert: {}\n{extra}", record.id);
        task("active", "Ship it", &line)
    }
}

#[test]
fn an_owed_id_is_written_into_the_note_with_the_line_without_a_call() {
    // Google made the item in the list of the record, whatever the note says now.
    for extra in ["", "googleTaskListId: list-own\n"] {
        let fx = Fixture::new();
        let record = fx.owed();
        fx.note("tasks/done/moved.md", &fx.with_line(&record, extra));
        fx.note(PATH, &task("active", "Another task", ""));
        settled((fx.drained(&record), fx.log()));
        let note = fx.read("tasks/done/moved.md");
        assert!(note.contains("googleTaskId: g-9"), "{note}");
        assert!(note.contains("googleTaskListId: list-7"), "{note}");
        assert!(!note.contains(&record.id), "{note}");
        assert!(!fx.read(PATH).contains("g-9"));
    }
}

#[test]
fn an_owed_id_is_not_written_while_two_notes_have_the_line() {
    let fx = Fixture::new();
    let record = fx.owed();
    let note = fx.with_line(&record, "");
    fx.note(PATH, &note);
    fx.note("tasks/active/copy.md", &note);
    held(
        (fx.drained(&record), fx.log()),
        &[PATH, "tasks/active/copy.md", "g-9"],
    );
    assert_eq!(fx.read(PATH), note);
    assert_eq!(fx.read("tasks/active/copy.md"), note);
}

#[test]
fn an_owed_id_that_the_note_has_ends_the_request() {
    let fx = Fixture::new();
    let record = fx.owed();
    fx.note(PATH, &task("active", "Ship it", "googleTaskId: g-9\n"));
    settled((fx.drained(&record), fx.log()));
}

#[test]
fn an_id_that_the_person_removed_after_the_write_is_not_written_again() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    fx.drained(&record);
    assert_eq!(fx.record(&record.id).link_pending, Some(false));
    let cleared = task("active", "Ship it", "");
    fx.note(PATH, &cleared);
    // As if the ledger write after the note had failed.
    let record = fx.stored(fx.record(&record.id), |record| {
        record.status = OutboxStatus::RetryNeeded;
        record.next_retry_at = None;
        record.last_error = Some("write_back_failed: ledger".to_string());
    });
    settled((fx.drained(&record), fx.log()));
    assert_eq!(fx.read(PATH), cleared);
}

#[test]
fn a_gone_item_is_created_again_only_when_the_note_names_its_list() {
    let fx = Fixture::new();
    let note = task("active", "Ship it", "googleTaskId: g-1\n");
    fx.note(PATH, &note);
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-1");
    fx.drain(&fx.gws("gws", GONE), NOW);
    fx.drain(&fx.gws("gws", GONE), LATER);
    let row = fx.record(&record.id);
    assert_eq!(row.google_task_id, "g-1");
    let reason = row.last_error.unwrap();
    for needle in ["googleTaskListId", PATH] {
        assert!(reason.contains(needle), "{reason}");
    }
    assert_eq!(fx.calls("tasks insert"), 0);
    assert_eq!(fx.read(PATH), note);

    fx.set(PATH, "googleTaskListId", Some("list-7"));
    fx.drain(&fx.gws("gws", GONE), "2026-07-22T12:00:00+09:00");
    let between = fx.read(PATH);
    assert!(between.contains(&record.id), "{between}");
    assert!(!between.contains("g-1"), "{between}");
    fx.drain(&fx.gws("gws", GONE), "2026-07-23T12:00:00+09:00");
    assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("tasks insert"), 1);
    assert!(fx.read(PATH).contains("googleTaskId: g-new"));
}

#[test]
fn a_stop_between_the_note_and_the_record_continues_as_the_new_insert() {
    let fx = Fixture::new();
    // The note has lost the gone ID; the record still names it.
    let record = fx.gone("g-old");
    fx.note(PATH, &fx.with_line(&record, "googleTaskListId: list-7\n"));
    let row = fx.drained(&record);
    sent((row, fx.log()), &["tasks insert", "list-7"]);
    assert!(fx.read(PATH).contains("googleTaskId: g-1"));
}

#[test]
fn an_update_does_not_go_to_another_item_that_its_note_names_now() {
    let fx = Fixture::new();
    // The same stop, and then a person linked the note to another item.
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-old");
    let other = "googleTaskId: g-other\ngoogleTaskListId: list-7\n";
    let raw = fx.with_line(&record, other);
    fx.note(PATH, &raw);
    let row = fx.drained(&record);
    assert_eq!(fx.log(), "", "no call");
    assert_ne!(row.status, OutboxStatus::Synced);
    let reason = row.last_error.unwrap();
    assert!(reason.contains("note_relinked"), "{reason}");
    assert!(
        reason.contains("g-old") && reason.contains("g-other"),
        "{reason}"
    );
    assert_eq!(fx.read(PATH), raw);

    // The first next step that it names: the other item is right.
    fx.note(PATH, &task("active", "Ship it", other));
    fx.drain(&fx.gws("gws", OK), LATER);
    settled((fx.record(&record.id), fx.log()));

    // The second one: this item is right.
    let fx = Fixture::new();
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-old");
    fx.note(PATH, &fx.with_line(&record, other));
    fx.drained(&record);
    let own = "googleTaskId: g-old\ngoogleTaskListId: list-7\n";
    fx.note(PATH, &fx.with_line(&record, own));
    fx.drain(&fx.gws("gws", OK), LATER);
    sent((fx.record(&record.id), fx.log()), &["tasks patch", "g-old"]);
}

#[test]
fn a_list_is_not_written_into_another_note_with_the_same_path_or_file_name() {
    let titles = [("Another task", false), ("Ship it", true)];
    let cases = titles.map(|case| [("tasks/archive/task.md", case), (PATH, case)]);
    for (moved, (title, ends)) in cases.into_iter().flatten() {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = unknown(&fx, OutboxOp::Upsert);
        fs::remove_file(fx.work().join(PATH)).unwrap();
        let raw = task("done", title, "googleTaskId: g-9\n");
        fx.note(moved, &raw);
        let row = fx.drained(&record);
        assert_eq!(fx.log(), "", "no call");
        assert_eq!(row.status == OutboxStatus::Synced, ends);
        assert_eq!(fx.read(moved) != raw, ends);
        if !ends {
            let reason = row.last_error.unwrap();
            assert!(reason.contains(moved), "{reason}");
            assert!(reason.contains(&record.id), "{reason}");
        }
    }
}

#[test]
fn a_calendar_is_not_written_into_another_note_with_the_same_path_or_file_name() {
    let titles = [("Another event", false), ("Meet", true)];
    let cases = titles.map(|case| [("tasks/archive/task.md", case), (PATH, case)]);
    for (moved, (title, ends)) in cases.into_iter().flatten() {
        let fx = Fixture::new();
        fx.config();
        fx.note(PATH, &event("Meet", ""));
        let record = unknown(&fx, OutboxOp::CalendarUpsert);
        fs::remove_file(fx.work().join(PATH)).unwrap();
        let raw = event(title, "calendarEventId: e-9\n");
        fx.note(moved, &raw);
        let row = fx.drained(&record);
        assert_eq!(row.status == OutboxStatus::Synced, ends);
        assert_eq!(fx.read(moved) != raw, ends);
    }
}

#[test]
fn a_held_insert_keeps_its_own_list() {
    let fx = Fixture::new();
    let plain = task("active", "Ship it", "");
    fx.note(PATH, &plain);
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    // The request line cannot be added to a header on one line.
    let raw = "---\n{status: active, googleTaskListId: list-other}\n---\n# Ship it\n";
    fx.note(PATH, raw);
    let row = fx.drained(&record);
    assert_eq!(fx.log(), "", "no call");
    assert_eq!(row.status, OutboxStatus::RetryNeeded);
    assert_eq!(row.google_task_list_id.as_deref(), Some("list-7"));
    fx.note(PATH, &plain);
    fx.drain(&fx.gws("gws", OK), LATER);
    assert!(fx.log().contains("list-7"), "{}", fx.log());
    assert!(!fx.log().contains("list-other"), "{}", fx.log());
}

#[test]
fn a_calendar_note_that_changed_names_itself_and_the_calendar_sync() {
    let fx = Fixture::new();
    fx.config();
    fx.note(PATH, &event("Meet", ""));
    fx.queue(OutboxOp::CalendarUpsert, PATH, "");
    // While Google answers, the note asks for another calendar.
    let body = format!(
        "cd '{}' && {{ echo ---; echo 'calendarId: c-other'; tail -n +2 {PATH}; }} > n && mv n {PATH}\n{CREATED}",
        fx.work().display()
    );
    let gws = fx.gws("gws", &body);
    let error = task_integrations_drain(fx.work_path(), NOW.to_string(), Some(gws)).unwrap_err();
    assert!(error.contains(PATH), "{error}");
    assert!(error.contains("run the calendar sync again"), "{error}");
    assert!(!error.contains("Refresh Tasks"), "{error}");
}

#[test]
fn an_older_insert_is_sent_only_when_nothing_shows_an_attempt() {
    type Change = fn(&mut OutboxRecord);
    let as_queued: Change = |_| {};
    let refused: Change = |record| {
        record.status = OutboxStatus::RetryNeeded;
        record.attempts = 1;
        record.last_error = Some("{\"error\":{\"code\":400,\"message\":\"Bad\"}}".to_string());
    };
    for change in [as_queued, refused] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.link_pending = None;
            change(record);
        });
        sent((fx.drained(&record), fx.log()), &["tasks insert"]);
    }

    let failed: Change = |record| {
        record.status = OutboxStatus::RetryNeeded;
        record.attempts = 1;
        record.last_error = Some("connection reset".to_string());
    };
    let signed_out: Change = |record| {
        record.status = OutboxStatus::AuthBlocked;
        record.last_error = Some("the run ended".to_string());
    };
    let tried: Change = |record| record.attempts = 1;
    let touched: Change = |record| record.updated_at = LATER.to_string();
    for (case, change) in [failed, signed_out, tried, touched].into_iter().enumerate() {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.link_pending = None;
            change(record);
        });
        let ids = [record.id.clone()];
        let gws = fx.gws("gws", CREATED);
        fx.drain(&gws, LATER);
        // Also when the person chooses it.
        let outcome = drain_counting(
            fx.work_path(),
            LATER.to_string(),
            Some(gws),
            Some(&ids),
            |_| true,
        )
        .unwrap();
        assert_eq!(fx.log(), "", "case {case}");
        let reason = outcome.unfinished[0].reason.clone();
        assert!(reason.contains("Look for it in Google Tasks"), "{reason}");
        assert!(reason.contains(&record.id), "{reason}");
    }
}

#[test]
fn a_new_request_says_that_it_owes_nothing_and_keeps_its_revision() {
    let fx = Fixture::new();
    let record = fx.insert(PATH);
    assert_eq!(record.link_pending, Some(false));
    let mut older = record.clone();
    older.link_pending = None;
    assert_eq!(record_revision(&record), record_revision(&older));
    older.link_pending = Some(true);
    assert_ne!(record_revision(&record), record_revision(&older));
}

#[test]
fn a_request_waits_while_another_one_for_the_same_item_is_being_sent() {
    let fx = Fixture::new();
    fx.note(PATH, &task("done", "Ship it", "googleTaskId: g-1\n"));
    let first = fx.queue(OutboxOp::Upsert, PATH, "g-1");
    let second = fx.queue(OutboxOp::Complete, PATH, "g-1");
    let mut sending = first.clone();
    sending.status = OutboxStatus::Syncing;
    let records = [sending, second.clone()];
    let guard = InsertGuard::new(fx.work(), &records);
    let Decision::Hold(reason) = guard.decide(&second) else {
        panic!("the second request must wait");
    };
    assert!(reason.contains(&first.id), "{reason}");
}

#[test]
fn an_answered_request_ends_in_a_run_that_another_one_stops() {
    for answered_first in [true, false] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        fx.note(
            "tasks/active/b.md",
            &task("active", "Ship it", "googleTaskId: g-2\n"),
        );
        let mut ids = [fx.insert(PATH).id, fx.insert(PATH).id];
        ids.sort();
        let (answered, stopping) = match answered_first {
            true => (&ids[0], &ids[1]),
            false => (&ids[1], &ids[0]),
        };
        fx.stored(fx.record(answered), |record| {
            record.task_path = "tasks/active/b.md".to_string();
            record.status = OutboxStatus::AuthBlocked;
            record.last_error = Some(send_gate::unknown_insert_text(record, ""));
        });
        // The answer cannot be saved: the call damages its own record.
        let body = format!(
            "echo '{{' > '{}'\n{CREATED}",
            record_path(fx.work(), stopping).display()
        );
        let gws = fx.gws("gws", &body);
        let result = task_integrations_drain(fx.work_path(), NOW.to_string(), Some(gws));
        assert!(result.is_err(), "the other request stops the run");
        assert_eq!(fx.record(answered).status, OutboxStatus::Synced);
    }
}

#[test]
fn a_task_note_and_its_calendar_copy_hold_the_event_they_name() {
    let link = "calendarEventId: g-1\n";
    for recorded in [PATH, "calendar/copy.md"] {
        let fx = Fixture::new();
        fx.config();
        fx.note(PATH, &event("From the task", link));
        fx.note("calendar/copy.md", &event("From the copy", link));
        let record = fx.queue(OutboxOp::CalendarUpsert, recorded, "g-1");
        held((fx.drained(&record), fx.log()), &[PATH, "calendar/copy.md"]);
    }
}

/// An insert into `list-9` or `c-9` whose answer was lost.
pub(super) fn unknown(fx: &Fixture, op: OutboxOp) -> OutboxRecord {
    fx.stored(fx.queue(op, PATH, ""), |record| {
        if op.is_calendar() {
            record.calendar_id = Some("c-9".to_string());
        } else {
            record.google_task_list_id = Some("list-9".to_string());
        }
        record.status = OutboxStatus::AuthBlocked;
        record.last_error = Some(send_gate::unknown_insert_text(record, ""));
    })
}

#[test]
fn an_id_written_by_hand_gets_the_list_or_calendar_of_the_request() {
    for with_line in [true, false] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = unknown(&fx, OutboxOp::Upsert);
        let line = if with_line {
            fx.with_line(&record, "googleTaskId: g-9\n")
        } else {
            task("active", "Ship it", "googleTaskId: g-9\n")
        };
        fx.note(PATH, &line);
        settled((fx.drained(&record), fx.log()));
        let note = fx.read(PATH);
        assert!(note.contains("googleTaskListId: list-9"), "{note}");
        assert!(!note.contains(&record.id), "{note}");
    }

    let fx = Fixture::new();
    fx.config();
    fx.note(PATH, &event("Meet", ""));
    let record = unknown(&fx, OutboxOp::CalendarUpsert);
    fx.note(PATH, &event("Meet", "calendarEventId: e-9\n"));
    settled((fx.drained(&record), fx.log()));
    assert!(
        fx.read(PATH).contains("calendarId: c-9"),
        "{}",
        fx.read(PATH)
    );

    // The person names the list too, so it stays.
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = unknown(&fx, OutboxOp::Upsert);
    fx.note(
        PATH,
        &fx.with_line(&record, "googleTaskId: g-9\ngoogleTaskListId: list-own\n"),
    );
    settled((fx.drained(&record), fx.log()));
    assert!(fx.read(PATH).contains("googleTaskListId: list-own"));
}

#[test]
fn two_possible_notes_of_an_unknown_insert_ask_for_its_line() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = unknown(&fx, OutboxOp::Upsert);
    let other = "tasks/done/task-2.md";
    fx.note(PATH, &task("active", "Ship it", "googleTaskId: g-9\n"));
    fx.note(other, &task("active", "Ship it too", "googleTaskId: g-8\n"));
    let row = fx.drained(&record);
    let reason = row.last_error.clone().unwrap();
    let line = format!("Write the line \"googleTaskInsert: {}\"", record.id);
    for needle in [PATH, other, &line] {
        assert!(reason.contains(needle), "{reason}");
    }
    assert_eq!(row.status, OutboxStatus::AuthBlocked);
    assert!(!fx.read(PATH).contains("list-9") && !fx.read(other).contains("list-9"));

    fx.set(PATH, "googleTaskInsert", Some(&record.id));
    settled((fx.drained(&record), fx.log()));
    assert!(fx.read(PATH).contains("list-9"));
    assert!(!fx.read(other).contains("list-9"));
}

#[test]
fn an_owed_event_id_comes_with_the_calendar_that_has_the_event() {
    let fx = Fixture::new();
    fx.config();
    fx.note(PATH, &event("Meet", ""));
    let record = fx.stored(fx.queue(OutboxOp::CalendarUpsert, PATH, ""), |record| {
        record.google_task_id = "e-9".to_string();
        record.calendar_id = Some("c-9".to_string());
        record.link_pending = Some(true);
    });
    let line = format!("calendarEventInsert: {}\ncalendarId: c-other\n", record.id);
    fx.note(PATH, &event("Meet", &line));
    settled((fx.drained(&record), fx.log()));
    let note = fx.read(PATH);
    assert!(
        note.contains("calendarEventId: e-9") && note.contains("calendarId: c-9"),
        "{note}"
    );
}

#[test]
fn an_owed_event_id_leaves_a_link_of_digits_as_it_is() {
    // YAML reads such an ID as a number. The check before the call reads it too.
    for (id, calendar) in [
        ("calendarEventId: 12345", "calendarId: project"),
        ("calendar_event_id: 12345", "calendar_id: 678"),
    ] {
        let fx = Fixture::new();
        fx.config();
        let record = fx.stored(fx.queue(OutboxOp::CalendarUpsert, PATH, ""), |record| {
            record.google_task_id = "12345".to_string();
            record.link_pending = Some(true);
        });
        let line = format!("calendarEventInsert: {}\n", record.id);
        fx.note(PATH, &event("Meet", &format!("{id}\n{calendar}\n{line}")));
        settled((fx.drained(&record), fx.log()));
        let raw = event("Meet", &format!("{id}\n{calendar}\n"));
        assert_eq!(fx.read(PATH), raw);
    }
}

#[test]
fn a_run_without_gws_does_not_read_the_notes_again_for_each_request() {
    let reads = |requests: usize| {
        let fx = Fixture::new();
        for number in 0..requests {
            let rel = format!("tasks/active/n-{number}.md");
            fx.note(&rel, &task("active", "Ship it", ""));
            fx.queue(OutboxOp::Upsert, &rel, "");
        }
        let count = || send_gate::NOTE_READS.with(std::cell::Cell::get);
        let before = count();
        let missing = fx.work().join("no-gws").display().to_string();
        let _ = task_integrations_drain(fx.work_path(), NOW.to_string(), Some(missing));
        count() - before
    };
    let one = reads(1);
    assert!(one > 0);
    assert_eq!(reads(5), one);
}

#[test]
fn a_note_that_names_another_list_by_now_is_not_created_again() {
    let fx = Fixture::new();
    fx.config();
    fx.note(
        PATH,
        &task(
            "active",
            "Ship it",
            "googleTaskId: g-1\ngoogleTaskListId: list-7\n",
        ),
    );
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-1");
    // While Google answers, the person moves the task to another list.
    let body = moved_during_the_call(&fx, "list-7", "list-8");
    fx.drain(&fx.gws("gws", &body), NOW);
    let note = fx.read(PATH);
    assert!(note.contains("googleTaskId: g-1"), "{note}");
    assert!(!note.contains(&record.id), "{note}");
    let _ = fs::remove_file(&fx.calls);
    fx.drain(&fx.gws("gws", CREATED), LATER);
    assert!(fx.log().contains("list-8"), "{}", fx.log());
    assert_eq!(fx.calls("tasks insert"), 0);
}

#[test]
fn a_note_that_names_another_calendar_by_now_is_not_created_again() {
    let fx = Fixture::new();
    let main = "        main: { id: c-main, label: Main }\n";
    let other = format!("{main}        other: {{ id: c-8, label: Other }}\n");
    fx.note("workspace.config.yaml", &CONFIG.replace(main, &other));
    let link = "calendarEventId: e-1\ncalendarId: main\n";
    fx.note(PATH, &event("Meet", link));
    let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "e-1");
    let body = moved_during_the_call(&fx, ": main", ": c-8");
    fx.drain(&fx.gws("gws", &body), NOW);
    let note = fx.read(PATH);
    assert!(note.contains("calendarEventId: e-1"), "{note}");
    assert!(!note.contains(&record.id), "{note}");
    let _ = fs::remove_file(&fx.calls);
    fx.drain(&fx.gws("gws", CREATED), LATER);
    let log = fx.log();
    let row = fx.record(&record.id);
    assert!(
        log.contains("c-8") && log.contains("patch"),
        "{log} {row:?}"
    );
    assert!(!log.contains("insert"), "{log}");
}

#[test]
fn the_key_of_the_settings_is_the_calendar_that_google_answered_for() {
    let fx = Fixture::new();
    fx.config();
    let link = "calendarEventId: e-1\ncalendarId: main\n";
    fx.note(PATH, &event("Meet", link));
    fx.queue(OutboxOp::CalendarUpsert, PATH, "e-1");
    fx.drain(&fx.gws("gws", GONE), NOW);
    assert!(!fx.read(PATH).contains("e-1"), "{}", fx.read(PATH));
}

/// Google has no item with this ID, and the person edits the note meanwhile.
fn moved_during_the_call(fx: &Fixture, from: &str, to: &str) -> String {
    let note = fx.work().join(PATH);
    let note = note.display();
    format!("sed 's/{from}/{to}/' '{note}' > '{note}.new' && mv '{note}.new' '{note}'\n{GONE}")
}

#[test]
fn an_update_of_an_older_version_is_sent_although_the_note_has_the_id() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship v2", "googleTaskId: g-1\n"));
    let record = fx.stored(fx.queue(OutboxOp::Upsert, PATH, "g-1"), |record| {
        record.link_pending = None;
        record.status = OutboxStatus::RetryNeeded;
        record.attempts = 1;
        record.last_error = Some("write_back_failed: disk full".to_string());
    });
    // A first try without gws stores what the record owes.
    let missing = fx.work().join("no-gws").display().to_string();
    let _ = task_integrations_drain(fx.work_path(), NOW.to_string(), Some(missing));
    let retry = fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
    sent((fx.drained(&retry), fx.log()), &["Ship v2", "g-1"]);
}

#[test]
fn a_deleted_event_leaves_the_note_that_moved_during_the_call() {
    leaves_the_moved_note("echo '{}'\n");
}

#[test]
fn an_event_deleted_before_leaves_the_note_that_moved_during_the_call() {
    leaves_the_moved_note("echo '{\"error\":{\"code\":410}}'; exit 1\n");
}

fn leaves_the_moved_note(answer: &str) {
    let fx = Fixture::new();
    fx.config();
    fx.note(PATH, &task("active", "Meet", "calendarEventId: e-1\n"));
    fx.queue(OutboxOp::CalendarDelete, PATH, "e-1");
    let body = format!(
        "cd '{}' && mkdir -p tasks/done && mv {PATH} tasks/done/task.md\n{answer}",
        fx.work().display()
    );
    fx.drain(&fx.gws("gws", &body), NOW);
    // Google's 404 or 410 removes the request, an answer keeps it as sent.
    let left = list_records(fx.work()).unwrap();
    assert!(left.iter().all(|row| row.status == OutboxStatus::Synced));
    let note = fx.read("tasks/done/task.md");
    assert!(!note.contains("e-1"), "{note}");
}

#[test]
fn an_id_written_by_hand_into_a_note_outside_the_tasks_folder_is_completed() {
    let fx = Fixture::new();
    let record = unknown(&fx, OutboxOp::Upsert);
    let moved = "calendar/task.md";
    fx.note(moved, &task("active", "Ship it", "googleTaskId: g-9\n"));
    settled((fx.drained(&record), fx.log()));
    assert!(fx.read(moved).contains("googleTaskListId: list-9"));
}

#[test]
fn an_insert_that_ends_unsent_takes_its_line_out_of_the_note() {
    let fx = Fixture::new();
    fx.config();
    let link = "calendarEventId: e-1\ncalendarId: main\n";
    fx.note(PATH, &event("Meet", link));
    let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "e-1");
    // Google no longer has the event, so the next try would create it again.
    fx.drain(&fx.gws("gws", GONE), NOW);
    let raw = fx.read(PATH);
    assert!(raw.contains(&record.id), "{raw}");
    // The person cancels it before that try.
    let raw = raw.replacen("---\n", "---\nstatus: cancelled\n", 1);
    fx.note(PATH, &raw);
    let _ = fs::remove_file(&fx.calls);
    fx.drain(&fx.gws("gws", CREATED), LATER);
    assert_eq!(fx.log(), "");
    let row = fx.record(&record.id);
    assert_eq!(row.status, OutboxStatus::Synced, "{row:?}");
    assert!(!fx.read(PATH).contains(&record.id), "{}", fx.read(PATH));
}

#[test]
fn a_refused_insert_takes_its_line_out_of_a_copy_made_during_the_call() {
    let copy = "tasks/active/copy.md";
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let body = format!(
        "cd '{}' && grep -q {} {PATH} && cp {PATH} {copy}\necho '{{\"error\":{{\"code\":400,\"message\":\"Invalid Value\"}}}}'; exit 1\n",
        fx.work().display(),
        record.id
    );
    fx.drain(&fx.gws("gws", &body), NOW);
    for rel in [PATH, copy] {
        assert!(!fx.read(rel).contains(&record.id), "{}", fx.read(rel));
    }
}

#[test]
fn the_line_of_an_unknown_insert_in_two_notes_holds_it() {
    let copy = "tasks/active/copy.md";
    let fx = Fixture::new();
    let record = unknown(&fx, OutboxOp::Upsert);
    let link = "googleTaskId: g-9\ngoogleTaskListId: list-9\n";
    fx.note(PATH, &fx.with_line(&record, link));
    fx.note(copy, &fx.with_line(&record, ""));
    let row = fx.drained(&record);
    held((row, fx.log()), &[PATH, copy, &record.id]);
    assert_eq!(fx.read(PATH), fx.with_line(&record, link));
    assert_eq!(fx.read(copy), fx.with_line(&record, ""));
}

#[test]
fn a_write_conflict_names_the_next_step_for_its_kind_of_note() {
    let fx = Fixture::new();
    fx.note(PATH, &event("Meet", ""));
    let workspace = crate::atask_lock::AtaskWorkspaceLock::acquire(fx.work()).unwrap();
    let conflict =
        |op| send_gate::replace_note(&workspace, fx.work(), op, PATH, "older", "new").unwrap_err();
    let calendar = conflict(OutboxOp::CalendarUpsert);
    assert!(
        calendar.contains("run the calendar sync again"),
        "{calendar}"
    );
    assert!(calendar.contains(PATH), "{calendar}");
    assert!(conflict(OutboxOp::Upsert).contains("Refresh Tasks"));
}

/// An older version stored the same error for a finished insert and an update.
fn failed_write_back(fx: &Fixture) -> OutboxRecord {
    fx.stored(fx.queue(OutboxOp::Upsert, PATH, "g-1"), |record| {
        record.link_pending = None;
        record.status = OutboxStatus::RetryNeeded;
        record.last_error = Some("write_back_failed: disk full".to_string());
    })
}

#[test]
fn an_older_write_back_error_stays_until_every_note_is_read() {
    let broken = "tasks/active/broken.md";
    let damaged = |header: &str| format!("---\nstatus: active\n{header}bad: [\n---\n# Ship v2\n");
    let retry = |fx: &Fixture, id: &str| {
        let row = fx.stored(fx.record(id), |record| record.next_retry_at = None);
        (fx.drained(&row), fx.log())
    };

    // The unread note has the ID: the request is an update that is still to send.
    let fx = Fixture::new();
    let record = failed_write_back(&fx);
    let id = &record.id;
    fx.note(broken, &damaged("googleTaskId: g-1\n"));
    for _ in 0..2 {
        let (row, log) = retry(&fx, id);
        assert_eq!(row.link_pending, None);
        held((row, log), &["write_back_failed", broken]);
    }
    fx.note(broken, &task("active", "Ship v2", "googleTaskId: g-1\n"));
    sent(retry(&fx, id), &["patch", "Ship v2", "g-1"]);

    // It has only the line: the insert is done and owes its ID.
    let fx = Fixture::new();
    let record = failed_write_back(&fx);
    let id = &record.id;
    let line = format!("googleTaskInsert: {id}\n");
    fx.note(broken, &damaged(&line));
    let (row, log) = retry(&fx, id);
    let text = row.last_error.clone().unwrap();
    assert!(!text.contains("nothing was sent"), "{text}");
    assert_eq!(row.link_pending, Some(true));
    held((row, log), &[broken, "g-1"]);
    fx.note(broken, &task("active", "Ship v2", &line));
    settled(retry(&fx, id));
    assert!(fx.read(broken).contains("googleTaskId: g-1"));
}

#[test]
fn an_older_write_back_error_stays_while_a_copy_has_the_id() {
    let trashed = ".maru/trash/tasks/old.md";
    for original in ["tasks/active/original.md", trashed] {
        let fx = Fixture::new();
        let copy = "tasks/active/copy.md";
        let record = failed_write_back(&fx);
        let retry = || {
            let row = fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
            (fx.drained(&row), fx.log())
        };
        fx.note(original, &fx.with_line(&record, ""));
        fx.note(copy, &task("active", "Ship it", "googleTaskId: g-1\n"));
        for _ in 0..2 {
            let (row, log) = retry();
            assert_eq!(row.link_pending, None);
            held((row, log), &["write_back_failed", original]);
        }
        // The person takes the ID out of the copy, as the message says.
        fx.note(copy, &task("active", "Another task", ""));
        if original == trashed {
            fx.rename(trashed, PATH);
        }
        settled(retry());
        let note = fx.read(if original == trashed { PATH } else { original });
        assert!(note.contains("googleTaskId: g-1"), "{note}");
    }
}

#[test]
fn an_older_write_back_error_stays_while_the_note_with_the_line_is_unread() {
    let trashed = ".maru/trash/tasks/old.md";
    for original in ["tasks/active/original.md", trashed] {
        let fx = Fixture::new();
        let copy = "tasks/active/copy.md";
        let record = failed_write_back(&fx);
        let retry = || {
            let row = fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
            (fx.drained(&row), fx.log())
        };
        let text = fx.with_line(&record, "");
        fx.note(original, &text.replace('\n', "\r\n"));
        fx.note(copy, &task("active", "Ship it", "googleTaskId: g-1\n"));
        for _ in 0..2 {
            held(retry(), &[original]);
        }
        // The person saves the note as the message says, and takes the ID out of
        // the copy.
        fx.note(original, &text);
        fx.note(copy, &task("active", "Another task", ""));
        if original == trashed {
            fx.rename(trashed, PATH);
        }
        settled(retry());
        let note = fx.read(if original == trashed { PATH } else { original });
        assert!(note.contains("googleTaskId: g-1"), "{note}");
    }
}

#[test]
fn a_refused_insert_stays_while_a_damaged_note_may_have_its_line() {
    let broken = "tasks/active/broken.md";
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let body = format!(
        "cd '{}' && sed 's/^status.*/bad: [/' {PATH} > {broken}\necho '{{\"error\":{{\"code\":400,\"message\":\"Invalid Value\"}}}}'; exit 1\n",
        fx.work().display(),
    );
    fx.drain(&fx.gws("gws", &body), NOW);
    let text = fx.record(&record.id).last_error.unwrap();
    for needle in ["Invalid Value", "cannot remove the line", broken] {
        assert!(text.contains(needle), "{needle} is not in {text}");
    }
    assert!(fx.read(broken).contains(&record.id));
}

#[test]
fn a_refused_update_says_why_although_its_note_lost_the_link_meanwhile() {
    let moved = "calendar/moved.md";
    let fx = Fixture::new();
    fx.config();
    fx.note(moved, &event("Meet v2", "calendarEventId: g-1\n"));
    let record = fx.queue(OutboxOp::CalendarUpsert, "calendar/first.md", "g-1");
    let failure = gws_failure_script(401, "Request had invalid authentication credentials.");
    let body = format!(
        "cd '{}' && sed 's/g-1/g-2/' {moved} > new && mv new {moved}\n{}",
        fx.work().display(),
        failure.trim_start_matches("#!/bin/sh\n")
    );
    fx.drain(&fx.gws("gws", &body), NOW);
    let row = fx.record(&record.id);
    let text = row.last_error.unwrap_or_default();
    assert!(text.contains("invalid authentication"), "{text}");
    assert!(fx.read(moved).contains("g-2"));
}

#[test]
fn a_gone_item_is_created_again_only_in_the_list_google_answered_for() {
    let fx = Fixture::new();
    let link = "googleTaskId: g-1\ngoogleTaskListId: list-7\n";
    fx.note(PATH, &task("active", "Ship it", link));
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-1");
    fx.drain(&fx.gws("gws", GONE), NOW);
    assert!(fx.read(PATH).contains(&record.id), "{}", fx.read(PATH));

    // The person moves the task before the new item is made.
    fx.set(PATH, "googleTaskListId", Some("list-8"));
    fx.drain(&fx.gws("gws", GONE), LATER);
    assert_eq!(fx.calls("tasks insert"), 0, "{}", fx.log());
    let reason = fx.record(&record.id).last_error.unwrap();
    for needle in ["container_changed", "g-1", "list-7", "list-8", PATH] {
        assert!(reason.contains(needle), "{needle} is not in {reason}");
    }

    fx.set(PATH, "googleTaskListId", Some("list-7"));
    fx.drain(&fx.gws("gws", GONE), "2026-07-23T12:00:00+09:00");
    assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("tasks insert"), 1);
}

#[test]
fn a_gone_event_is_created_again_only_in_the_calendar_google_answered_for() {
    let main = "        main: { id: c-main, label: Main }\n";
    let other = format!(
        "{main}        other: {{ id: c-8, label: Other }}\n        \"678\": {{ id: c-6, label: Digits }}\n"
    );
    for (named, inserts) in [
        ("calendarId: main", 1),
        ("calendarId: c-main", 1),
        ("calendarId: other", 0),
        ("calendarId: c-8", 0),
        // YAML reads digits without quotes as a number.
        ("calendarId: 678", 0),
        ("calendar_id: 678", 0),
    ] {
        let fx = Fixture::new();
        fx.note("workspace.config.yaml", &CONFIG.replace(main, &other));
        let link = "calendarEventId: e-1\ncalendarId: main\n";
        fx.note(PATH, &event("Meet", link));
        let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "e-1");
        fx.drain(&fx.gws("gws", GONE), NOW);
        assert!(!fx.read(PATH).contains("e-1"), "{}", fx.read(PATH));
        let unlinked = fx.read(PATH);
        assert!(unlinked.contains("calendarId: main\n"), "{unlinked}");
        fx.note(PATH, &unlinked.replace("calendarId: main", named));
        fx.drain(&fx.gws("gws", GONE), LATER);
        let row = fx.record(&record.id);
        assert_eq!(fx.calls("insert"), inserts, "{named}: {row:?}");
        if inserts == 0 {
            let reason = row.last_error.unwrap();
            assert!(reason.contains("container_changed"), "{reason}");
            let kept = fx.read(PATH);
            assert!(kept.contains(&format!("{named}\n")), "{kept}");
        }
    }
}

#[test]
fn an_unknown_insert_whose_id_is_gone_by_the_write_stays_unknown() {
    // An editor saved an older text after Maru judged the note.
    for op in [OutboxOp::Upsert, OutboxOp::CalendarUpsert] {
        for listed in [true, false] {
            let fx = Fixture::new();
            fx.config();
            fx.note(PATH, &event("Meet", ""));
            let mut record = fx.stored(unknown(&fx, op), |record| {
                if !listed {
                    record.google_task_list_id = None;
                    record.calendar_id = None;
                }
            });
            let raw = fx.read(PATH);
            let work = fx.work();
            let workspace = AtaskWorkspaceLock::acquire(work).unwrap();
            let request = outbox_transaction_request(work).unwrap();
            let reason = with_path_transactions(request, |lease| {
                send_gate::finish_without_call(&workspace, lease, work, &mut record)
            })
            .unwrap_err();
            assert!(reason.starts_with(PROVIDER_OUTCOME_UNKNOWN), "{reason}");
            assert!(reason.contains(&record.id), "{reason}");
            assert_eq!(fx.read(PATH), raw);
        }
    }
}

#[test]
fn a_request_line_without_the_id_does_not_prove_that_the_item_is_gone() {
    let fx = Fixture::new();
    // An update failed, and a person removed the link but not the line.
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-1");
    fx.note(PATH, &fx.with_line(&record, "googleTaskListId: list-7\n"));
    let needles = ["note_unlinked", PATH, &record.id, "g-1"];
    held((fx.drained(&record), fx.log()), &needles);

    let fx = Fixture::new();
    fx.config();
    let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "e-1");
    let line = format!("calendarEventInsert: {}\ncalendarId: main\n", record.id);
    fx.note(PATH, &event("Meet", &line));
    let needles = ["note_unlinked", PATH, &record.id, "e-1"];
    held((fx.drained(&record), fx.log()), &needles);
}

#[test]
fn an_older_answer_does_not_prove_that_the_item_of_a_later_call_is_gone() {
    let fx = Fixture::new();
    // Google said that the item is gone, but it is there again by the next call.
    let record = fx.gone("g-1");
    let link = "googleTaskId: g-1\ngoogleTaskListId: list-7\n";
    fx.note(PATH, &fx.with_line(&record, link));
    let busy = "echo '{\"error\":{\"code\":503,\"message\":\"Busy\"}}'; exit 1\n";
    fx.drain(&fx.gws("gws", busy), NOW);
    assert_eq!(fx.calls("patch"), 1, "{}", fx.log());
    assert_eq!(fx.record(&record.id).gone_item, None);

    fx.set(PATH, "googleTaskId", None);
    fx.drain(&fx.gws("gws", GONE), LATER);
    assert_eq!(fx.calls("tasks insert"), 0, "{}", fx.log());
    let reason = fx.record(&record.id).last_error.unwrap();
    assert!(reason.contains("note_unlinked"), "{reason}");
}

const COPY: &str = "tasks/active/copy.md";
const LINKS: [(OutboxOp, &str, &str, &str); 2] = [
    (
        OutboxOp::Upsert,
        "googleTaskId",
        "googleTaskListId",
        "list-7",
    ),
    (
        OutboxOp::CalendarUpsert,
        "calendarEventId",
        "calendarId",
        "main",
    ),
];

/// A note whose item Google confirmed as gone: it has the line of the request and
/// its list or calendar, and no ID. With the text it had before.
fn replacing(op: OutboxOp) -> (Fixture, OutboxRecord, String) {
    let (_, id, container, named) = LINKS.into_iter().find(|link| link.0 == op).unwrap();
    let fx = Fixture::new();
    fx.config();
    let link = format!("{id}: g-1\n{container}: {named}\n");
    let raw = if op.is_calendar() {
        event("Meet", &link)
    } else {
        task("active", "Ship it", &link)
    };
    fx.note(PATH, &raw);
    let record = fx.queue(op, PATH, "g-1");
    fx.drain(&fx.gws("gws", GONE), NOW);
    let between = fx.read(PATH);
    assert!(between.contains(&record.id), "{between}");
    assert!(!between.contains("g-1"), "{between}");
    (fx, record, raw)
}

#[test]
fn a_gone_item_is_not_created_again_while_its_note_names_no_list_or_calendar() {
    for (op, _, container, named) in LINKS {
        let (fx, record, _) = replacing(op);
        // The person moves the note and removes the key before the new item is made.
        fx.rename(PATH, "tasks/active/moved.md");
        fx.set("tasks/active/moved.md", container, None);
        fx.drain(&fx.gws("gws", GONE), LATER);
        let row = fx.record(&record.id);
        assert_eq!(fx.calls("insert"), 0, "{op:?}: {row:?}");
        assert_eq!(row.status, OutboxStatus::RetryNeeded);
        let reason = row.last_error.unwrap();
        for needle in ["container_changed", "g-1", container, "moved.md"] {
            assert!(reason.contains(needle), "{needle} is not in {reason}");
        }

        fx.set("tasks/active/moved.md", container, Some(named));
        fx.drain(&fx.gws("gws", GONE), "2026-07-23T12:00:00+09:00");
        assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
        assert_eq!(fx.calls("insert"), 1);
    }
}

#[test]
fn a_gone_item_is_not_created_again_while_another_file_may_have_its_id() {
    for (op, ..) in LINKS {
        for crlf in [false, true] {
            let (fx, record, raw) = replacing(op);
            let copy = if crlf { raw.replace('\n', "\r\n") } else { raw };
            fx.note(COPY, &copy);
            fx.drain(&fx.gws("gws", GONE), LATER);
            let row = fx.record(&record.id);
            assert_eq!(fx.calls("insert"), 0, "{op:?} {crlf}: {row:?}");
            assert_eq!(row.status, OutboxStatus::RetryNeeded);
            let reason = row.last_error.unwrap();
            for needle in ["g-1", COPY] {
                assert!(reason.contains(needle), "{needle} is not in {reason}");
            }
            assert_eq!(fx.read(COPY), copy);

            fs::remove_file(fx.work().join(COPY)).unwrap();
            fx.drain(&fx.gws("gws", GONE), "2026-07-23T12:00:00+09:00");
            assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
            assert_eq!(fx.calls("insert"), 1);
        }
    }
}

#[test]
fn a_copy_with_the_gone_id_gets_no_new_item_while_the_first_one_waits() {
    for (op, id, ..) in LINKS {
        // Maru may have stopped before it took the gone ID out of the record, and
        // the item may be the first note or the copy.
        for (stopped, copy_is_it) in [(false, false), (false, true), (true, false)] {
            let case = format!("{op:?} {stopped} {copy_is_it}");
            let (fx, first, raw) = replacing(op);
            if stopped {
                let mut record = fx.record(&first.id);
                record.google_task_id = "g-1".to_string();
                write_record(fx.work(), &record).unwrap();
            }
            fx.note(COPY, &raw);
            let second = fx.queue(op, COPY, "g-1");
            for now in [LATER, "2026-07-22T12:00:00+09:00"] {
                fx.drain(&fx.gws("gws", GONE), now);
            }
            assert_eq!(fx.calls("insert"), 0, "{case}: {}", fx.log());
            assert_eq!(fx.calls("patch"), 1, "{case}: {}", fx.log());
            assert_eq!(fx.read(COPY), raw);
            for row in [&first, &second].map(|record| fx.record(&record.id)) {
                assert_eq!(row.status, OutboxStatus::RetryNeeded);
                let reason = row.last_error.unwrap();
                for needle in ["g-1", PATH, COPY] {
                    assert!(reason.contains(needle), "{needle} is not in {reason}");
                }
            }

            // The person says which note is the item: only that one gets the new ID.
            fx.set(COPY, id, None);
            if copy_is_it {
                let key = ["googleTaskInsert", "calendarEventInsert"][op.is_calendar() as usize];
                fx.set(PATH, key, None);
                fx.set(COPY, key, Some(&first.id));
            }
            for now in ["2026-07-24T12:00:00+09:00", "2026-07-25T12:00:00+09:00"] {
                fx.drain(&fx.gws("gws", GONE), now);
            }
            for row in [&first, &second].map(|record| fx.record(&record.id)) {
                assert_eq!(row.status, OutboxStatus::Synced, "{case}: {row:?}");
            }
            assert_eq!(fx.calls("insert"), 1, "{case}: {}", fx.log());
            assert_eq!(fx.read(COPY).contains("g-new"), copy_is_it, "{case}");
            assert_eq!(fx.read(PATH).contains("g-new"), !copy_is_it, "{case}");
        }
    }
}

#[test]
fn an_item_whose_new_id_is_in_no_note_is_not_created_again() {
    for (op, id, ..) in LINKS {
        let (fx, first, raw) = replacing(op);
        let second = fx.queue(op, PATH, "g-1");
        // While the new item is made, an editor saves the note as it was before.
        fx.note("old.txt", &raw);
        let old = format!("cd '{}' && cp old.txt {PATH}\n", fx.work().display());
        let gws = fx.gws("gws", &format!("{old}{GONE}"));
        let ids = [first.id.clone()];
        let run = drain_counting(
            fx.work_path(),
            LATER.into(),
            Some(gws),
            Some(&ids[..]),
            |_| true,
        );
        assert!(run.unwrap_err().contains("local_commit_failed"), "{op:?}");
        let row = fx.record(&first.id);
        assert_eq!(row.google_task_id, "g-new", "{op:?}: {row:?}");
        assert_eq!((fx.calls("patch"), fx.calls("insert")), (1, 1), "{op:?}");
        assert_eq!(fx.read(PATH), raw);

        let moved = "tasks/active/new-name.md";
        fx.rename(PATH, moved);
        for now in ["2026-07-22T12:00:00+09:00", "2026-07-23T12:00:00+09:00"] {
            fx.drain(&fx.gws("gws", GONE), now);
        }
        let calls = (fx.calls("patch"), fx.calls("insert"));
        assert_eq!(calls, (1, 1), "{op:?}: {}", fx.log());
        assert_eq!(fx.read(moved), raw);
        let reason = fx.record(&second.id).last_error.unwrap();
        for needle in ["g-1", "g-new", moved, id] {
            assert!(reason.contains(needle), "{needle} is not in {reason}");
        }

        // The person writes the new ID in place of the old one.
        fx.set(moved, id, Some("g-new"));
        fx.drain(&fx.gws("gws", GONE), "2026-07-24T12:00:00+09:00");
        assert_eq!(fx.record(&first.id).status, OutboxStatus::Synced, "{op:?}");
        let calls = (fx.calls("patch"), fx.calls("insert"));
        assert_eq!(calls, (1, 1), "{op:?}: {}", fx.log());
    }
}

#[test]
fn an_ignored_note_with_two_different_calendars_holds_the_delete_of_its_event() {
    for op in [OutboxOp::CalendarDelete, OutboxOp::CalendarUpsert] {
        let fx = Fixture::new();
        fx.config();
        fx.note(".maruignore", "tasks/active\n");
        let days = "calendarEventId: e-1\ncalendarId: main\ncalendar_id: project\n";
        fx.note(PATH, &event("Meet", days));
        let record = fx.queue(op, PATH, "e-1");
        let needles = ["note_ambiguous", PATH, "main", "project"];
        held((fx.drained(&record), fx.log()), &needles);
    }
}

/// Google said that `g-1` is gone, so a note that names it again (an editor saved its
/// older text during the call) does not say which item the lost reply was about.
#[test]
fn the_gone_id_does_not_answer_the_insert_that_replaces_it() {
    let fx = Fixture::new();
    let old = task(
        "active",
        "Ship it",
        "googleTaskId: g-1\ngoogleTaskListId: list-7\n",
    );
    fx.note(PATH, &old);
    let id = fx.queue(OutboxOp::Upsert, PATH, "g-1").id;
    fx.drain(&fx.gws("gws-gone", GONE), NOW);
    assert_eq!(fx.record(&id).gone_item.as_deref(), Some("g-1"));
    let moved = "tasks/active/renamed.md";
    fx.rename(PATH, moved);
    let saved = format!(
        "printf '%s' '{old}' > '{}'\necho lost\n",
        fx.work().join(moved).display()
    );
    fx.drain(&fx.gws("gws-lost", &saved), LATER);
    assert_eq!(fx.read(moved), old);
    let row = fx.record(&id);
    assert!(send_gate::insert_unconfirmed(&row), "{:?}", row.last_error);

    // Neither this request nor a newer one of the note makes another item.
    let next = fx.queue(OutboxOp::Upsert, moved, "g-1").id;
    fx.drain(&fx.gws("gws", GONE), LATER);
    assert_eq!(fx.calls("insert"), 1);
    assert!(send_gate::insert_unconfirmed(&fx.record(&id)));
    let reason = fx.record(&next).last_error.unwrap();
    assert!(reason.contains("g-1"), "{reason}");
    assert_eq!(fx.read(moved), old);

    // The new ID does, and so does the old one in a list that Google never denied.
    for link in [("g-new", "list-7"), ("g-1", "list-8")] {
        let answered = old.replace("g-1", link.0).replace("list-7", link.1);
        fx.note(moved, &answered);
        let row = fx.record(&id);
        assert_eq!(fx.drained(&row).status, OutboxStatus::Synced, "{link:?}");
        write_record(fx.work(), &row).unwrap();
    }
}
