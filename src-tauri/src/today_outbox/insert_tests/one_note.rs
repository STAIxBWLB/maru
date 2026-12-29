//! A request is sent, and its result written, only when exactly one note belongs
//! to it (#790). Each test covers a way in which that was not checked.

use super::note_check::{event, held, sent, settled, task, CONFIG, PATH};
use super::write_back::unknown;
use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

const COPY: &str = "tasks/active/copy.md";
const TRASHED: &str = ".maru/trash/tasks/old.md";
const LINKED: &str = "calendarEventId: g-1\ncalendarId: main\n";

fn refused(message: &str) -> String {
    format!("echo '{{\"error\":{{\"code\":400,\"message\":\"{message}\"}}}}'; exit 1\n")
}

/// Runs `edit` in the workspace while gws is called, then answers with `reply`.
fn during(fx: &Fixture, edit: &str, reply: &str) -> String {
    let body = format!("cd '{}' && {edit}\n{reply}", fx.work().display());
    fx.gws("gws", &body)
}

impl Fixture {
    fn trash(&self, raw: &str) {
        self.note(TRASHED, raw);
    }

    /// `tasks/backlog` is a link to the folder `target`.
    fn link_bucket(&self, target: &str) {
        for dir in [target, "tasks"] {
            fs::create_dir_all(self.work().join(dir)).unwrap();
        }
        let link = self.work().join("tasks/backlog");
        symlink(self.work().join(target), link).unwrap();
    }

    fn store(&self, record: &OutboxRecord) {
        write_record(self.work(), record).unwrap();
    }
}

#[test]
fn a_second_name_does_not_hide_a_note_from_the_calendar() {
    let fx = Fixture::new();
    fx.config();
    fx.link_bucket("calendar/plans");
    fx.note("calendar/plans/meet.md", &event("Meet", LINKED));
    let record = fx.queue(OutboxOp::CalendarDelete, "calendar/plans/meet.md", "g-1");
    settled((fx.drained(&record), fx.log()));
}

#[test]
fn a_delete_compares_the_calendar_it_is_sent_to_with_read_only() {
    let fx = Fixture::new();
    // The settings key `primary` now means another calendar.
    let config = CONFIG
        .replace("main: { id: c-main", "primary: { id: c-other")
        .replace("default_calendar: main", "default_calendar: primary")
        .replace("id: c-shared", "id: primary");
    fx.note("workspace.config.yaml", &config);
    let mut record = fx.queue(OutboxOp::CalendarDelete, PATH, "g-1");
    record.calendar_id = Some("primary".to_string());
    fx.store(&record);
    held((fx.drained(&record), fx.log()), &["read_only", "primary"]);
}

#[test]
fn an_event_insert_is_not_sent_for_a_note_the_calendar_does_not_see() {
    let fx = Fixture::new();
    fx.config();
    fx.link_bucket("elsewhere");
    let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "");
    let line = format!("calendarEventInsert: {}\n", record.id);
    fx.note("elsewhere/task.md", &event("Meet", &line));
    settled((fx.drained(&record), fx.log()));
}

#[test]
fn a_task_in_a_linked_bucket_is_still_sent() {
    let fx = Fixture::new();
    fx.link_bucket("elsewhere");
    fx.note("elsewhere/task.md", &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, "tasks/backlog/task.md", "");
    sent((fx.drained(&record), fx.log()), &["Ship it"]);
}

#[test]
fn a_new_id_is_not_written_into_a_note_that_replaced_the_one_of_the_request() {
    for (op, other) in [
        (OutboxOp::Upsert, task("active", "Another", "")),
        (OutboxOp::CalendarUpsert, event("Another", "")),
    ] {
        let fx = Fixture::new();
        fx.config();
        let mine = if op.is_calendar() {
            event("Meet", "")
        } else {
            task("active", "Ship it", "")
        };
        fx.note(PATH, &mine);
        fx.note("other.txt", &other);
        let record = fx.queue(op, PATH, "");
        fx.drain(&during(&fx, &format!("cp other.txt {PATH}"), CREATED), NOW);
        assert_eq!(fx.read(PATH), other);
        let row = fx.record(&record.id);
        assert_eq!(row.google_task_id, "g-new");
        assert_ne!(row.status, OutboxStatus::Synced);
        let reason = row.last_error.unwrap();
        assert!(reason.contains(&record.id), "{reason}");
    }
}

#[test]
fn maru_writes_only_into_the_text_it_judged() {
    type Text = fn(&str) -> String;
    let cases: [(OutboxOp, Text); 2] = [
        (OutboxOp::Upsert, |title| task("active", title, "")),
        (OutboxOp::CalendarUpsert, |title| event(title, LINKED)),
    ];
    for (op, text) in cases {
        let fx = Fixture::new();
        let (judged, now) = (text("Ship it"), text("Another"));
        fx.note(PATH, &now);
        let mut call = fx.queue(op, PATH, "");
        let changed = send_gate::note_changed(fx.work(), &call, &judged).unwrap();
        for needle in [PATH, "next sync"] {
            assert!(changed.contains(needle), "{changed}");
        }
        assert_eq!(send_gate::note_changed(fx.work(), &call, &now), None);
        let lock = AtaskWorkspaceLock::acquire(fx.work()).unwrap();
        send_gate::mark_note(&lock, fx.work(), &call, &judged).unwrap_err();
        call.google_task_id = "g-9".to_string();
        if op.is_calendar() {
            let judged = event("Meet", "");
            crate::calendar_sync::write_back_event_id(&lock, fx.work(), &call, &judged)
                .unwrap_err();
            crate::calendar_sync::forget_event(&lock, fx.work(), PATH, &text("Meet")).unwrap_err();
        } else {
            write_back_task_id(&lock, fx.work(), &call, &judged).unwrap_err();
        }
        assert_eq!(fx.read(PATH), now);
    }
}

#[test]
fn an_insert_never_takes_the_place_of_another_line() {
    let fx = Fixture::new();
    let mut other = fx.queue(OutboxOp::Upsert, "tasks/active/b.md", "");
    // Google no longer has the item of B, and its insert waits.
    other.link_pending = Some(false);
    other.next_retry_at = Some(LATER.to_string());
    other.attempts = 1;
    other.status = OutboxStatus::RetryNeeded;
    fx.store(&other);
    let raw = fx.with_line(&other, "");
    fx.note(PATH, &raw);
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let row = fx.drained(&record);
    let line = format!("googleTaskInsert: {}", other.id);
    held(
        (row, fx.log()),
        &[PATH, &line, &format!("{}.json", other.id)],
    );
    assert_eq!(fx.read(PATH), raw);
}

#[test]
fn a_note_with_the_line_of_another_insert_does_not_answer_an_unknown_one() {
    for op in [OutboxOp::Upsert, OutboxOp::CalendarUpsert] {
        let fx = Fixture::new();
        fx.config();
        let record = unknown(&fx, op);
        let mut other = fx.queue(op, "tasks/active/b.md", "g-8");
        other.status = OutboxStatus::Synced;
        fx.store(&other);
        let raw = if op.is_calendar() {
            let link = format!("calendarEventInsert: {}\ncalendarEventId: g-8\n", other.id);
            event("Meet", &link)
        } else {
            fx.with_line(&other, "googleTaskId: g-8\n")
        };
        fx.note("tasks/done/task.md", &raw);
        held((fx.drained(&record), fx.log()), &[&record.id]);
        assert_eq!(fx.read("tasks/done/task.md"), raw);
    }
}

#[test]
fn a_line_in_the_trash_holds_the_id_it_waits_for() {
    let fx = Fixture::new();
    let record = fx.owed();
    let raw = fx.with_line(&record, "");
    fx.trash(&raw);
    // Each run is after the time of the next try that the one before it set.
    let run = |now| {
        fx.drain(&fx.gws("gws", "exit 1\n"), now);
        (fx.record(&record.id), fx.log())
    };
    let line = format!("googleTaskInsert: {}", record.id);
    let file = format!("{}.json", record.id);
    held(run(NOW), &[TRASHED, &line, &file]);
    fx.note(COPY, &raw);
    let (row, log) = run(LATER);
    assert_eq!(row.attempts, 2);
    held((row, log), &[TRASHED, &line, &file]);
    for rel in [TRASHED, COPY] {
        assert_eq!(fx.read(rel), raw);
    }
    fs::remove_file(fx.work().join(TRASHED)).unwrap();
    settled(run("2026-07-21T15:00:00+09:00"));
    assert!(fx.read(COPY).contains("g-9"));
}

#[test]
fn a_refused_insert_stays_while_the_trash_has_its_line() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let edit = format!("mkdir -p .maru/trash/tasks && cp {PATH} {TRASHED}");
    fx.drain(&during(&fx, &edit, &refused("Invalid Value")), NOW);
    assert!(!fx.read(PATH).contains(&record.id));
    assert!(fx.read(TRASHED).contains(&record.id));
    let reason = fx.record(&record.id).last_error.unwrap();
    for needle in ["Invalid Value", TRASHED, &record.id] {
        assert!(reason.contains(needle), "{needle}: {reason}");
    }
}

#[test]
fn a_completion_that_was_not_sent_does_not_let_a_reopen_be_queued() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", "googleTaskId: g-1\n"));
    let record = fx.queue(OutboxOp::Complete, PATH, "g-1");
    settled((fx.drained(&record), fx.log()));
    assert!(!has_synced_complete(fx.work(), "g-1").unwrap());

    fx.note(PATH, &task("done", "Ship it", "googleTaskId: g-1\n"));
    let record = fx.queue(OutboxOp::Complete, PATH, "g-1");
    sent((fx.drained(&record), fx.log()), &["completed"]);
    assert!(has_synced_complete(fx.work(), "g-1").unwrap());
}

#[test]
fn two_deleted_notes_hold_the_completion_whatever_they_say() {
    let link = "googleTaskId: g-1\n";
    for other in ["active", "done"] {
        let fx = Fixture::new();
        fx.trash(&task("done", "Ship it", link));
        fx.note(".maru/trash/tasks/new.md", &task(other, "Ship it", link));
        let record = fx.queue(OutboxOp::Complete, PATH, "g-1");
        held(
            (fx.drained(&record), fx.log()),
            &[TRASHED, ".maru/trash/tasks/new.md"],
        );
    }
}

#[test]
fn deleted_notes_with_one_list_in_two_ways_agree_about_a_delete() {
    for (named, agrees) in [("list-7", true), ("list-8", false)] {
        let fx = Fixture::new();
        let mut insert = fx.queue(OutboxOp::Upsert, "tasks/active/first.md", "g-1");
        insert.status = OutboxStatus::Synced;
        fx.store(&insert);
        // One names its list, the other has the line of the insert into list-7.
        let list = format!("googleTaskId: g-1\ngoogleTaskListId: {named}\n");
        fx.trash(&task("done", "Ship it", &list));
        let raw = fx.with_line(&insert, "googleTaskId: g-1\n");
        fx.note(".maru/trash/tasks/new.md", &raw);
        let record = fx.queue(OutboxOp::Delete, PATH, "g-1");
        let run = (fx.drained(&record), fx.log());
        if agrees {
            sent(run, &["delete", "list-7"]);
        } else {
            held(run, &[TRASHED, ".maru/trash/tasks/new.md"]);
        }
    }
}

#[test]
fn a_deleted_event_is_forgotten_only_after_every_note_was_read() {
    let fx = Fixture::new();
    fx.config();
    let raw = event("Meet", &format!("status: cancelled\n{LINKED}"));
    fx.note(PATH, &raw);
    fx.note("copy.txt", &raw.replace('\n', "\r\n"));
    let ledger = crate::calendar_sync::ledger_path(fx.work());
    let update = fx.queue(OutboxOp::CalendarUpsert, PATH, "g-1");
    crate::calendar_sync::remember_event(fx.work(), &update).unwrap();
    fs::remove_file(record_path(fx.work(), &update.id)).unwrap();
    let linked = || fs::read_to_string(&ledger).unwrap().contains("g-1");
    assert!(linked());
    let record = fx.queue(OutboxOp::CalendarDelete, PATH, "g-1");
    // An editor saves a copy during the call that Maru cannot read.
    let gone = "echo '{}'\n";
    fx.drain(&during(&fx, &format!("cp copy.txt {COPY}"), gone), NOW);
    let row = fx.record(&record.id);
    assert_ne!(row.status, OutboxStatus::Synced);
    let reason = row.last_error.unwrap();
    assert!(reason.contains(COPY), "{reason}");
    assert!(linked());
    assert_eq!(fx.read(PATH), raw);

    fs::remove_file(fx.work().join(COPY)).unwrap();
    fx.drain(&fx.gws("gws", gone), LATER);
    assert!(!fx.read(PATH).contains("calendarEventId"));
    assert!(!linked());
}

#[test]
fn a_run_without_gws_reads_the_outbox_once_for_all_requests() {
    let reads = |requests: usize| {
        let fx = Fixture::new();
        for number in 0..requests {
            let rel = format!("tasks/active/n-{number}.md");
            fx.note(&rel, &task("active", "Ship it", ""));
            fx.queue(OutboxOp::Upsert, &rel, "");
        }
        let count = || send_gate::OUTBOX_READS.with(std::cell::Cell::get);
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
fn a_finished_request_does_not_add_its_folder_to_the_search() {
    for (status, searched) in [(OutboxStatus::Synced, false), (OutboxStatus::Ready, true)] {
        let fx = Fixture::new();
        let mut old = fx.queue(OutboxOp::Upsert, "former/active/old.md", "g-7");
        old.status = status;
        fx.store(&old);
        let damaged = "former/active/damaged.md";
        fx.note(damaged, "x");
        let file = fx.work().join(damaged);
        fs::set_permissions(&file, fs::Permissions::from_mode(0)).unwrap();
        fx.note(PATH, &task("active", "Ship it", "googleTaskId: g-1\n"));
        let record = fx.queue(OutboxOp::Upsert, PATH, "g-1");
        let run = (fx.drained(&record), fx.log());
        if searched {
            assert!(run.0.last_error.unwrap().contains(damaged));
        } else {
            sent(run, &["g-1"]);
        }
    }
}

#[test]
fn two_requests_of_one_note_are_sent_in_one_run() {
    let fx = Fixture::new();
    fx.config();
    fx.note(PATH, &event("Ship it", ""));
    let new_task = fx.queue(OutboxOp::Upsert, PATH, "");
    let mut new_event = fx.queue(OutboxOp::CalendarUpsert, PATH, "");
    new_event.calendar.as_mut().unwrap().summary = "Ship it".to_string();
    fx.store(&new_event);
    // The first one changes the note before the second one is judged.
    fx.drain(&fx.gws("gws", CREATED), NOW);
    for id in [&new_task.id, &new_event.id] {
        let row = fx.record(id);
        assert_eq!(row.status, OutboxStatus::Synced, "{:?}", row.last_error);
        assert!(!fx.read(PATH).contains(id.as_str()));
    }
    let note = fx.read(PATH);
    for key in ["googleTaskId: g-new", "calendarEventId: g-new"] {
        assert!(note.contains(key), "{note}");
    }
}

#[test]
fn a_held_request_names_the_notes_of_today() {
    let fx = Fixture::new();
    let record = unknown(&fx, OutboxOp::Upsert);
    let raw = fx.with_line(&record, "");
    fx.note(PATH, &raw);
    fx.note(COPY, &raw);
    held((fx.drained(&record), fx.log()), &[PATH, COPY]);
    // The person moved the copy; the stored reason would name a wrong path.
    fx.rename(COPY, "tasks/done/copy.md");
    let row = fx.drained(&record);
    let reason = row.last_error.clone().unwrap();
    assert!(reason.contains("tasks/done/copy.md"), "{reason}");
    assert!(!reason.contains(COPY), "{reason}");
    // Nothing changed: the row is not written again.
    let file = record_path(fx.work(), &record.id);
    let before = fs::read(&file).unwrap();
    fx.drained(&record);
    assert_eq!(fs::read(&file).unwrap(), before);
}
