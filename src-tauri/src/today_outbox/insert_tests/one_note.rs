//! A request is sent, and its result written, only when exactly one note belongs
//! to it (#790). Each test covers a way in which that was not checked.

use super::note_check::{event, held, sent, settled, task, CONFIG, OK, PATH};
use super::write_back::{unknown, NEXT_DAY};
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
fn a_linked_calendar_folder_is_seen_below_any_tasks_root() {
    let fx = Fixture::new();
    fx.note(
        "workspace.config.yaml",
        &CONFIG.replace("  timezone", "  root: .\n  timezone"),
    );
    fx.note("events/meet.md", &event("Meet", LINKED));
    symlink(fx.work().join("events"), fx.work().join("calendar")).unwrap();
    let record = fx.queue(OutboxOp::CalendarDelete, "calendar/meet.md", "g-1");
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
        let request = outbox_transaction_request(fx.work()).unwrap();
        with_path_transactions(request, |lease| {
            send_gate::mark_note(&lock, lease, fx.work(), &call, &judged).unwrap_err();
            call.google_task_id = "g-9".to_string();
            // A note that has its link already gets nothing.
            let judged = if op.is_calendar() {
                event("Meet", "")
            } else {
                judged
            };
            write_back_ids(&lock, lease, fx.work(), &call, &judged).unwrap_err();
            if op.is_calendar() {
                crate::calendar_sync::forget_event(&lock, lease, fx.work(), PATH, &text("Meet"))
                    .unwrap_err();
            }
            Ok(())
        })
        .unwrap();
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
    for rel in [PATH, TRASHED] {
        assert!(fx.read(rel).contains(&record.id), "{rel}");
    }
    let reason = fx.record(&record.id).last_error.unwrap();
    assert!(reason.contains("Invalid Value"), "{reason}");
    let row = fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
    held((fx.drained(&row), fx.log()), &[PATH, TRASHED, &record.id]);
}

/// A calendar sync repeats only calendar requests, so the text that a sent
/// request leaves names what sends this one again.
#[test]
fn a_kept_line_names_what_repeats_the_request() {
    for (op, note, next, other) in [
        (
            OutboxOp::Upsert,
            task("active", "Ship it", ""),
            "; the next Retry ",
            "next sync",
        ),
        (
            OutboxOp::CalendarUpsert,
            event("Meet", ""),
            "; the next sync ",
            "next Retry",
        ),
    ] {
        for (edit, advice) in [
            (
                format!("mkdir -p .maru/trash/tasks && cp {PATH} {TRASHED}"),
                "Remove it from every note",
            ),
            (
                "chmod 500 tasks/active".to_string(),
                "Check the permissions",
            ),
        ] {
            let fx = Fixture::new();
            fx.config();
            fx.note(PATH, &note);
            let record = fx.queue(op, PATH, "");
            // The list is gone, so the request would end and take its line along.
            let gone = refused("Not Found").replace("400", "404");
            fx.drain(&during(&fx, &edit, &gone), NOW);
            let open = fs::Permissions::from_mode(0o700);
            fs::set_permissions(fx.work().join("tasks/active"), open).unwrap();
            let reason = fx.record(&record.id).last_error.unwrap();
            assert!(reason.contains("Not Found"), "{op:?}: {reason}");
            assert!(reason.contains(advice), "{op:?}: {reason}");
            assert!(reason.contains(next), "{op:?}: {reason}");
            assert!(!reason.contains(other), "{op:?}: {reason}");
        }
    }
}

#[test]
fn a_completion_that_was_not_sent_does_not_let_a_reopen_be_queued() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", "googleTaskId: g-1\n"));
    let record = fx.queue(OutboxOp::Complete, PATH, "g-1");
    settled((fx.drained(&record), fx.log()));
    assert!(!reopen_has_to_follow(fx.work(), "g-1").unwrap());

    fx.note(PATH, &task("done", "Ship it", "googleTaskId: g-1\n"));
    let record = fx.queue(OutboxOp::Complete, PATH, "g-1");
    sent((fx.drained(&record), fx.log()), &["completed"]);
    assert!(reopen_has_to_follow(fx.work(), "g-1").unwrap());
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
fn deleted_notes_with_and_without_the_default_list_agree_about_a_delete() {
    let fx = Fixture::new();
    fx.trash(&task(
        "done",
        "Ship it",
        "googleTaskId: g-1\ngoogleTaskListId: \"@default\"\n",
    ));
    fx.note(
        ".maru/trash/tasks/new.md",
        &task("done", "Ship it", "googleTaskId: g-1\n"),
    );
    let record = fx.stored(fx.queue(OutboxOp::Delete, PATH, "g-1"), |record| {
        record.google_task_list_id = None;
    });
    sent((fx.drained(&record), fx.log()), &["delete", "g-1"]);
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
fn a_deleted_event_is_not_forgotten_while_a_one_line_header_keeps_its_link() {
    let fx = Fixture::new();
    fx.config();
    let raw =
        "---\n{title: Meet, status: cancelled, calendarEventId: g-1, calendarId: main}\n---\n";
    fx.note(PATH, raw);
    let ledger = crate::calendar_sync::ledger_path(fx.work());
    let update = fx.queue(OutboxOp::CalendarUpsert, PATH, "g-1");
    crate::calendar_sync::remember_event(fx.work(), &update).unwrap();
    fs::remove_file(record_path(fx.work(), &update.id)).unwrap();
    let record = fx.queue(OutboxOp::CalendarDelete, PATH, "g-1");
    fx.drain(&fx.gws("gws", "echo '{}'\n"), NOW);
    let row = fx.record(&record.id);
    assert_eq!(row.status, OutboxStatus::RetryNeeded);
    let reason = row.last_error.unwrap();
    for needle in ["header_unsafe", PATH, "on each line"] {
        assert!(reason.contains(needle), "{needle}: {reason}");
    }
    assert_eq!(fx.read(PATH), raw);
    assert!(fs::read_to_string(&ledger).unwrap().contains("g-1"));
}

#[test]
fn a_run_without_gws_reads_the_outbox_and_the_notes_once_for_all_requests() {
    let reads = |requests: usize, damaged: bool| {
        let fx = Fixture::new();
        if damaged {
            fs::create_dir_all(outbox_dir_for(fx.work())).unwrap();
            fs::write(record_path(fx.work(), "damaged"), "{").unwrap();
        }
        let queue = |number| {
            let rel = format!("tasks/active/n-{number}.md");
            fx.note(&rel, &task("active", "Ship it", ""));
            fx.queue(OutboxOp::Upsert, &rel, "")
        };
        let queued: Vec<_> = (0..requests).map(queue).collect();
        let missing = fx.work().join("no-gws").display().to_string();
        send_gate::OUTBOX_READS.with(|reads| reads.set(0));
        send_gate::NOTE_READS.with(|reads| reads.set(0));
        let run = drain_reporting(fx.work_path(), NOW.to_string(), Some(missing), None, |_| {
            true
        });
        let counts = (
            send_gate::OUTBOX_READS.with(std::cell::Cell::take),
            send_gate::NOTE_READS.with(std::cell::Cell::take),
        );
        assert!(run.is_ok());
        for record in queued {
            let row = fx.record(&record.id);
            if damaged {
                assert_eq!(row.status, OutboxStatus::RetryNeeded);
                assert!(row.last_error.unwrap().contains("damaged.json"));
            } else {
                assert_eq!((row.status, row.attempts), (OutboxStatus::Ready, 0));
            }
        }
        counts
    };
    for damaged in [false, true] {
        let one = reads(1, damaged);
        assert!(one.0 > 0 && one.1 > 0);
        assert_eq!(reads(5, damaged), one, "damaged: {damaged}");
    }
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

#[test]
fn the_calendar_of_a_request_is_not_read_as_a_key_of_the_settings() {
    let run = |config: &str, id: &str, named: &str| {
        let fx = Fixture::new();
        fx.note("workspace.config.yaml", config);
        let link = format!("calendarEventId: {id}\n{named}");
        let link = if id.is_empty() { named } else { &link };
        fx.note(PATH, &event("Meet", link));
        let mut record = fx.queue(OutboxOp::CalendarUpsert, PATH, id);
        record.calendar_id = Some("primary".to_string());
        fx.store(&record);
        (fx.drained(&record), fx.log())
    };
    // The settings key `primary` now means another calendar.
    let renamed = CONFIG
        .replace("main: { id: c-main", "primary: { id: c-other")
        .replace("default_calendar: main", "default_calendar: primary");
    for id in ["g-1", ""] {
        // The ID that Maru wrote into the note is the one of the request too.
        for named in ["", "calendarId: primary\n"] {
            let (row, log) = run(&renamed, id, named);
            assert!(!log.contains("c-other"), "{log}");
            sent((row, log), &["primary"]);
        }
    }
    let closed = CONFIG.replace("id: c-shared", "id: primary");
    settled(run(&closed, "g-1", ""));
    settled(run(&closed, "g-1", "calendarId: primary\n"));
}

#[test]
fn an_id_in_one_note_and_the_line_in_another_hold_the_request() {
    let fx = Fixture::new();
    let record = fx.owed();
    let (own, copy) = (
        fx.with_line(&record, ""),
        task("active", "Ship it", "googleTaskId: g-9\n"),
    );
    fx.note(PATH, &own);
    fx.note(COPY, &copy);
    held((fx.drained(&record), fx.log()), &[PATH, COPY, "g-9"]);
    assert_eq!(fx.read(PATH), own);
    assert_eq!(fx.read(COPY), copy);

    // The same while the request is with Google.
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    fx.note(
        "copy.txt",
        &task("active", "Ship it", "googleTaskId: g-1\n"),
    );
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let created = "echo '{\"id\":\"g-1\"}'\n";
    fx.drain(&during(&fx, &format!("cp copy.txt {COPY}"), created), NOW);
    let row = fx.record(&record.id);
    assert_ne!(row.status, OutboxStatus::Synced);
    let reason = row.last_error.unwrap();
    assert!(reason.contains(PATH) && reason.contains(COPY), "{reason}");
    assert!(fx.read(PATH).contains(&record.id));

    // The next step that the message names ends it, without a second insert.
    fs::remove_file(fx.work().join(COPY)).unwrap();
    fx.drain(&fx.gws("gws", created), LATER);
    assert!(fx.read(PATH).contains("googleTaskId: g-1"));
    assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("tasks insert"), 1);
}

#[test]
fn a_copy_that_comes_during_a_refused_update_holds_the_next_try() {
    let fx = Fixture::new();
    let raw = task("active", "Ship it", "googleTaskId: g-1\n");
    fx.note(PATH, &raw);
    fx.note("copy.txt", &raw.replace('\n', "\r\n"));
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-1");
    let gone = "echo '{\"error\":{\"code\":404,\"message\":\"Not Found\"}}'; exit 1\n";
    fx.drain(&during(&fx, &format!("cp copy.txt {COPY}"), gone), NOW);
    fx.drain(&fx.gws("gws", OK), LATER);
    let reason = fx.record(&record.id).last_error.unwrap();
    assert!(reason.contains(COPY), "{reason}");
    assert_eq!(fx.read(PATH), raw);

    fs::remove_file(fx.work().join(COPY)).unwrap();
    fx.drain(&fx.gws("gws", OK), "2026-07-22T12:00:00+09:00");
    assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
    assert_eq!((fx.calls("patch"), fx.calls("insert")), (2, 0));
}

#[test]
fn a_note_file_that_is_a_link_stays_a_link() {
    let linked = |fx: &Fixture, target: &str, raw: &str| {
        fx.note(target, raw);
        fs::create_dir_all(fx.work().join("tasks/active")).unwrap();
        symlink(fx.work().join(target), fx.work().join(PATH)).unwrap();
    };
    let is_link = |fx: &Fixture| fx.work().join(PATH).is_symlink();

    let fx = Fixture::new();
    fx.config();
    let target = "calendar/meet.md";
    linked(
        &fx,
        target,
        &event("Meet", &format!("status: cancelled\n{LINKED}")),
    );
    let record = fx.queue(OutboxOp::CalendarDelete, target, "g-1");
    fx.drained(&record);
    assert!(is_link(&fx));
    assert!(!fx.read(target).contains("calendarEventId"));

    let fx = Fixture::new();
    let target = "tasks/plans/ship.md";
    linked(&fx, target, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    sent((fx.drained(&record), fx.log()), &["tasks insert"]);
    assert!(is_link(&fx));
    assert!(fx.read(target).contains("googleTaskId: g-1"));
}

/// A workspace with a managed one in it, and the path that leads to a note there.
struct Managed {
    fx: Fixture,
    path: &'static str,
    vault: PathBuf,
    _home: crate::atomic_file::phase08_06::Home,
}

const TARGET: &str = "vault/notes/ship.md";

impl Managed {
    fn new(op: OutboxOp) -> Self {
        let home = crate::atomic_file::phase08_06::Home::new();
        let fx = Fixture::new();
        fx.config();
        fs::create_dir_all(fx.work().join("tasks/active")).unwrap();
        // The calendar reads a folder that is a link, but no file that is one.
        let (link, target, path) = if op.is_calendar() {
            ("calendar", "vault/notes", "calendar/ship.md")
        } else {
            (PATH, TARGET, PATH)
        };
        symlink(fx.work().join(target), fx.work().join(link)).unwrap();
        // As registered: not the real path on macOS.
        let vault = fx.work().join("vault");
        crate::scratchpad::phase08_08::registry(&vault, "managed");
        Self {
            fx,
            path,
            vault,
            _home: home,
        }
    }

    fn versions(&self) -> usize {
        fs::read_dir(self.vault.join(".maru/versions")).map_or(0, |dir| dir.count())
    }

    #[track_caller]
    fn nothing_happened(&self, row: &OutboxRecord, raw: &str) {
        let reason = row.last_error.as_deref().unwrap_or_default();
        for part in [
            self.path,
            "nothing was sent",
            "managed note notes/ship.md",
            "Correct them in that note",
        ] {
            assert!(reason.contains(part), "{reason}");
        }
        assert_eq!(
            (self.fx.log(), self.fx.read(TARGET), self.versions()),
            (String::new(), raw.to_string(), 0)
        );
    }
}

/// What a managed workspace asks for, and a header without most of it.
const SCHEMA: &str =
    "description: Ship it\ntype: insight\ndomain: operations\ntopics:\n  - \"[[ops]]\"\n";
const NO_SCHEMA: &str = "description: Ship it\n";

#[test]
fn a_link_to_a_managed_note_is_written_like_an_edit_of_that_note() {
    for valid in [true, false] {
        // The line of a request that Google refused can be in the note already.
        for has_line in [false, true] {
            let managed = Managed::new(OutboxOp::Upsert);
            let fx = &managed.fx;
            let record = fx.queue(OutboxOp::Upsert, PATH, "");
            let mut extra = if valid { SCHEMA } else { NO_SCHEMA }.to_string();
            if has_line {
                extra += &format!("googleTaskInsert: {}\n", record.id);
            }
            let raw = task("active", "Ship it", &extra);
            fx.note(TARGET, &raw);
            let drained = fx.drained(&record);
            if valid {
                sent((drained, fx.log()), &["tasks insert"]);
                assert!(fx.read(TARGET).contains("googleTaskId: g-1"));
                // The line of the request and the ID are two writes.
                assert_eq!(managed.versions(), if has_line { 1 } else { 2 });
            } else {
                managed.nothing_happened(&drained, &raw);
            }
            assert!(fx.work().join(PATH).is_symlink());
        }
    }
}

#[test]
fn a_change_of_an_item_is_sent_only_when_its_managed_note_can_take_the_answer() {
    let task = |extra: &str| task("active", "Ship it", extra);
    let event = |extra: &str| event("Meet", extra);
    let cancelled = format!("status: cancelled\n{LINKED}");
    type Text<'a> = &'a dyn Fn(&str) -> String;
    let cases: [(OutboxOp, Text, &str, bool, &str); 5] = [
        (
            OutboxOp::Upsert,
            &task,
            "googleTaskId: g-1\n",
            true,
            "patch",
        ),
        (
            OutboxOp::CalendarUpsert,
            &event,
            "calendarEventId: g-1\n",
            true,
            "patch",
        ),
        (OutboxOp::CalendarDelete, &event, &cancelled, true, "delete"),
        // The answer brings nothing that the note does not have.
        (
            OutboxOp::Upsert,
            &task,
            "googleTaskId: g-1\ngoogleTaskListId: list-7\n",
            false,
            "patch",
        ),
        (OutboxOp::CalendarUpsert, &event, LINKED, false, "patch"),
    ];
    for (op, text, link, writes, call) in cases {
        for schema in [SCHEMA, NO_SCHEMA] {
            let managed = Managed::new(op);
            let fx = &managed.fx;
            let raw = text(&format!("{schema}{link}"));
            fx.note(TARGET, &raw);
            let drained = fx.drained(&fx.queue(op, managed.path, "g-1"));
            if writes && schema == NO_SCHEMA {
                managed.nothing_happened(&drained, &raw);
                continue;
            }
            assert!(fx.log().contains(call), "{op:?} {link}: {drained:?}");
            sent((drained, fx.log()), &[call, "g-1"]);
            assert_eq!(fx.read(TARGET) != raw, writes, "{op:?}");
            assert_eq!(managed.versions(), usize::from(writes), "{op:?}");
        }
    }
}

#[test]
fn an_error_of_the_version_folder_names_it() {
    let managed = Managed::new(OutboxOp::Upsert);
    let fx = &managed.fx;
    fx.note(TARGET, &task("active", "Ship it", SCHEMA));
    // A file is where the folder has to be.
    fx.note("vault/.maru/versions", "");
    let drained = fx.drained(&fx.queue(OutboxOp::Upsert, PATH, ""));
    held(
        (drained, fx.log()),
        &["vault/.maru/versions", "write into that folder"],
    );
}

#[test]
fn a_trash_folder_that_cannot_be_opened_is_not_an_empty_one() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.owed();
    fx.note(PATH, &fx.with_line(&record, ""));
    fx.trash(&fx.with_line(&record, ""));
    let folder = fx.work().join(".maru/trash");
    let mode = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    mode(0);
    let run = (fx.drained(&record), fx.log());
    mode(0o755);
    held(run, &[".maru/trash/tasks"]);
    assert!(!fx.read(PATH).contains("g-9"));
}

#[test]
fn a_new_id_leaves_no_other_list_or_calendar_next_to_it() {
    let calendar = ["calendarId", "calendar_id"].map(|key| (OutboxOp::CalendarUpsert, key));
    let list = ["googleTaskListId", "google_task_list_id"].map(|key| (OutboxOp::Upsert, key));
    for (op, key) in calendar.into_iter().chain(list) {
        for own in [None, Some("made-here")] {
            let fx = Fixture::new();
            fx.config();
            let mut record = fx.queue(op, PATH, "");
            record.google_task_id = "g-9".to_string();
            record.link_pending = Some(true);
            let own = own.map(str::to_string);
            let (raw, line) = if op.is_calendar() {
                record.calendar_id = own.clone();
                (event("Meet", "EXTRA"), "calendarEventInsert")
            } else {
                record.google_task_list_id = own.clone();
                (task("active", "Ship it", "EXTRA"), "googleTaskInsert")
            };
            fx.store(&record);
            let extra = format!("{line}: {}\n{key}: stale\n", record.id);
            fx.note(PATH, &raw.replace("EXTRA", &extra));
            settled((fx.drained(&record), fx.log()));
            let note = fx.read(PATH);
            assert!(note.contains("g-9") && !note.contains("stale"), "{note}");
            assert_eq!(note.contains("made-here"), own.is_some(), "{note}");
        }
    }
}

#[test]
fn text_below_another_key_is_not_the_field_of_the_note() {
    let below = "about: |\n  calendar_id: example\n  google_task_list_id: example\n  calendarId: example\n  googleTaskListId: example\n  kept\nmeta:\n  calendar_id: inner\n  google_task_list_id: inner\n  googleTaskId: inner\n  calendarEventId: inner\n  googleTaskInsert: inner\n  calendarEventInsert: inner\n";
    for (op, raw, container) in [
        (OutboxOp::Upsert, task("active", "Ship it", below), "list-7"),
        (OutboxOp::CalendarUpsert, event("Meet", below), "c-main"),
    ] {
        let fx = Fixture::new();
        fx.config();
        fx.note(PATH, &raw);
        let record = fx.queue(op, PATH, "");
        let row = fx.drained(&record);
        sent((row, fx.log()), &["insert", container]);
        let note = fx.read(PATH);
        assert!(note.contains(below) && note.contains("g-1"), "{note}");
    }
}

#[test]
fn an_unknown_insert_holds_its_note_under_every_name() {
    let alias = "tasks/backlog/alias.md";
    for (first, next) in [(PATH, alias), (alias, PATH), (PATH, PATH)] {
        let fx = Fixture::new();
        fx.note(PATH, NOTE);
        fx.link_bucket("store");
        symlink(fx.work().join(PATH), fx.work().join(alias)).unwrap();
        fx.queue(OutboxOp::Upsert, first, "");
        // An open editor saves its older text while the call runs.
        let saved = format!("printf '%s' '{NOTE}' > {PATH}");
        fx.drain(&during(&fx, &saved, BANNER), NOW);
        assert_eq!(fx.read(PATH), NOTE);

        fx.queue(OutboxOp::Upsert, next, "");
        fx.drain(&fx.gws("gws", CREATED), LATER);
        assert_eq!(fx.calls("tasks insert"), 1, "{first}, then {next}");
    }
}

#[test]
fn a_task_has_the_status_of_the_folder_tasks_shows_it_in() {
    let raw = "---\ngoogleTaskId: g-1\ngoogleTaskListId: list-7\n---\n# Ship it\n";
    let run = |op| {
        let fx = Fixture::new();
        fx.note(
            "workspace.config.yaml",
            "task_management:\n  root: work/todo\n",
        );
        let rel = "work/todo/archive/task.md";
        fx.note(rel, raw);
        fs::create_dir_all(fx.work().join("calendar")).unwrap();
        let link = fx.work().join("calendar/shortcut.md");
        symlink(fx.work().join(rel), link).unwrap();
        let record = fx.queue(op, rel, "g-1");
        (fx.drained(&record), fx.log())
    };
    settled(run(OutboxOp::Reopen));
    sent(run(OutboxOp::Complete), &["completed"]);
    sent(run(OutboxOp::Upsert), &["File: work/todo/archive/task.md"]);

    // Tasks does not list a file that is a link.
    let fx = Fixture::new();
    fx.note("tasks/archive/task.md", raw);
    fs::create_dir_all(fx.work().join("tasks/active")).unwrap();
    symlink(
        fx.work().join("tasks/archive/task.md"),
        fx.work().join(PATH),
    )
    .unwrap();
    let record = fx.queue(OutboxOp::Complete, PATH, "g-1");
    sent((fx.drained(&record), fx.log()), &["completed"]);

    // Tasks shows it in two folders with different states.
    for op in [OutboxOp::Reopen, OutboxOp::Complete] {
        let fx = Fixture::new();
        fx.note("tasks/archive/task.md", raw);
        fx.link_bucket("tasks/archive");
        let record = fx.queue(op, "tasks/archive/task.md", "g-1");
        let names = ["tasks/archive/task.md", "tasks/backlog/task.md", "status"];
        held((fx.drained(&record), fx.log()), &names);
    }
}

#[test]
fn the_line_of_another_item_does_not_name_the_list() {
    for (op, list, sends) in [
        (OutboxOp::Complete, None, false),
        (OutboxOp::Upsert, Some("list-7"), false),
        (OutboxOp::Complete, Some("list-7"), true),
    ] {
        let fx = Fixture::new();
        let mut other = fx.queue(OutboxOp::Upsert, COPY, "g-other");
        other.google_task_list_id = Some("list-other".to_string());
        other.status = OutboxStatus::Synced;
        fx.store(&other);
        let status = if op == OutboxOp::Complete {
            "done"
        } else {
            "active"
        };
        let extra = format!("googleTaskId: g-1\ngoogleTaskInsert: {}\n", other.id);
        fx.note(PATH, &task(status, "Ship it", &extra));
        let mut record = fx.queue(op, PATH, "g-1");
        record.google_task_list_id = list.map(str::to_string);
        fx.store(&record);
        let run = (fx.drained(&record), fx.log());
        if sends {
            sent(run, &["list-7"]);
        } else {
            held(run, &[PATH, "googleTaskListId", &other.id, "g-other"]);
        }
    }
}

#[test]
fn a_copy_with_the_gone_id_is_not_the_note_that_waits_for_the_new_one() {
    let fx = Fixture::new();
    // The note has lost the gone ID; the record and a copy still name it.
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-old");
    fx.note(PATH, &fx.with_line(&record, ""));
    fx.note(COPY, &task("active", "Ship it", "googleTaskId: g-old\n"));
    held((fx.drained(&record), fx.log()), &[PATH, COPY, "g-old"]);

    let fx = Fixture::new();
    fx.config();
    let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "g-old");
    let line = format!("calendarEventInsert: {}\n", record.id);
    fx.note(PATH, &event("Meet", &line));
    fx.note(COPY, &event("Meet", "calendarEventId: g-old\n"));
    held((fx.drained(&record), fx.log()), &[PATH, COPY, "g-old"]);
}

#[test]
fn an_excluded_name_does_not_hide_the_name_the_calendar_sees() {
    let own = "calendar/work/active/meet.md";
    for (op, queued) in [
        (OutboxOp::CalendarDelete, own),
        (OutboxOp::CalendarUpsert, "tasks/active/meet.md"),
    ] {
        let fx = Fixture::new();
        fx.config();
        fx.note(".maruignore", "tasks/\n");
        fx.note(own, &event("Meet", LINKED));
        let _ = fs::remove_dir_all(fx.work().join("tasks"));
        symlink(fx.work().join("calendar/work"), fx.work().join("tasks")).unwrap();
        let record = fx.queue(op, queued, "g-1");
        let run = (fx.drained(&record), fx.log());
        if op == OutboxOp::CalendarDelete {
            settled(run);
        } else {
            sent(run, &["patch", "g-1"]);
        }
    }
}

#[test]
fn a_copy_with_the_gone_id_is_not_taken_while_the_line_is_in_another_file() {
    for op in [OutboxOp::Upsert, OutboxOp::CalendarUpsert] {
        for (rel, crlf) in [(TRASHED, false), (PATH, true), (TRASHED, true)] {
            let fx = Fixture::new();
            fx.config();
            let record = fx.queue(op, PATH, "g-old");
            let (line, copy) = if op.is_calendar() {
                let line = format!("calendarEventInsert: {}\n", record.id);
                let copy = event("Meet", "calendarEventId: g-old\n");
                (event("Meet", &line), copy)
            } else {
                let copy = task("active", "Ship it", "googleTaskId: g-old\n");
                (fx.with_line(&record, ""), copy)
            };
            let line = if crlf {
                line.replace('\n', "\r\n")
            } else {
                line
            };
            fx.note(rel, &line);
            fx.note(COPY, &copy);
            held((fx.drained(&record), fx.log()), &[rel, &record.id]);
            assert_eq!((fx.read(rel), fx.read(COPY)), (line, copy));
        }
    }
}

#[test]
fn a_new_id_in_two_notes_with_the_line_holds_the_request() {
    let fx = Fixture::new();
    let record = fx.owed();
    let raw = fx.with_line(&record, "googleTaskId: g-9\n");
    fx.note(PATH, &raw);
    fx.note(COPY, &raw);
    held((fx.drained(&record), fx.log()), &[PATH, COPY, &record.id]);
}

#[test]
fn a_copy_with_the_new_id_does_not_end_a_request_whose_line_is_in_the_trash() {
    let trash = ".maru/trash/tasks/task.md";
    let fx = Fixture::new();
    let record = fx.owed();
    let copy = task("active", "Ship it", "googleTaskId: g-9\n");
    fx.note(trash, &fx.with_line(&record, ""));
    fx.note(COPY, &copy);
    held((fx.drained(&record), fx.log()), &[trash, &record.id]);
    assert_eq!(fx.read(COPY), copy);
}

#[test]
fn a_new_id_in_a_copy_does_not_end_the_call_while_the_trash_has_its_line() {
    let fx = Fixture::new();
    let plain = task("active", "Ship it", "");
    let copy = task("active", "Ship it", "googleTaskId: g-new\n");
    for (name, raw) in [(PATH, &plain), ("plain.txt", &plain), ("copy.txt", &copy)] {
        fx.note(name, raw);
    }
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    // During the call the marked note goes to the trash and an editor saves the
    // text it had before.
    let edit = format!(
        "mkdir -p .maru/trash/tasks && mv {PATH} {TRASHED} && cp plain.txt {PATH} && cp copy.txt {COPY}"
    );
    fx.drain(&during(&fx, &edit, CREATED), NOW);
    let row = fx.record(&record.id);
    assert_eq!(row.google_task_id, "g-new");
    assert_ne!(row.status, OutboxStatus::Synced);
    let reason = row.last_error.unwrap();
    assert!(reason.contains(TRASHED), "{reason}");
    assert_eq!(fx.read(COPY), copy);
}

#[test]
fn a_new_id_waits_when_its_header_cannot_be_changed_safely() {
    let fx = Fixture::new();
    fx.config();
    let odd = "meta: {\ncalendar_id: project,\n  extra: kept,\n}\n";
    fx.note(PATH, &event("Meet", odd));
    let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "");
    sent((fx.drained(&record), fx.log()), &["insert"]);
    let note = fx.read(PATH);
    assert!(note.contains(odd) && note.contains("g-1"), "{note}");

    let fx = Fixture::new();
    fx.config();
    let raw = event("Meet", &format!("{odd}calendar_id: main\n"));
    fx.note(PATH, &raw);
    let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "");
    fx.drain(&fx.gws("gws", CREATED), NOW);
    let row = fx.record(&record.id);
    assert_ne!(row.status, OutboxStatus::Synced);
    assert!(!row.google_task_id.is_empty(), "the item is not lost");
    assert!(row.last_error.unwrap().contains("header_unsafe"));
    assert!(fx.read(PATH).contains(odd));
    fx.drain(&fx.gws("gws", CREATED), LATER);
    assert_eq!(fx.calls("events insert"), 1);
}

#[test]
fn a_deleted_note_is_not_live_when_the_workspace_is_the_tasks_folder() {
    let named = "googleTaskId: g-1\ngoogleTaskListId: list-7\n";
    for (op, folder, needles) in [
        (OutboxOp::Upsert, "active", None),
        (OutboxOp::Delete, "active", Some(["tasks delete", "g-1"])),
    ] {
        let fx = Fixture::new();
        fx.note("workspace.config.yaml", "task_management:\n  root: .\n");
        fx.trash(&task(folder, "Deleted text", named));
        let record = fx.queue(op, "active/ship.md", "g-1");
        let result = (fx.drained(&record), fx.log());
        match needles {
            None => settled(result),
            Some(needles) => sent(result, &needles),
        }
    }
}

#[test]
fn a_deleted_note_is_not_live_when_a_bucket_leads_to_the_trash() {
    let named = "googleTaskId: g-1\ngoogleTaskListId: list-7\n";
    for (op, needles) in [
        (OutboxOp::Upsert, None),
        (OutboxOp::Delete, Some(["tasks delete", "g-1"])),
    ] {
        let fx = Fixture::new();
        fx.link_bucket(".maru/trash/tasks");
        fx.trash(&task("active", "Deleted text", named));
        let record = fx.queue(op, PATH, "g-1");
        let result = (fx.drained(&record), fx.log());
        match needles {
            None => settled(result),
            Some(needles) => sent(result, &needles),
        }
    }
}

#[test]
fn a_request_is_held_while_its_note_gives_two_different_ids() {
    let list = "googleTaskId: g-1\ngoogle_task_id: g-2\ngoogleTaskListId: list-7\n";
    let day = "calendarEventId: g-1\ncalendar_event_id: g-2\n";
    let trash = ".maru/trash/tasks/task.md";
    for (op, rel, raw) in [
        (OutboxOp::Upsert, PATH, task("active", "Ship it", list)),
        (OutboxOp::Complete, PATH, task("done", "Ship it", list)),
        (OutboxOp::Delete, PATH, task("active", "Ship it", list)),
        (OutboxOp::Delete, trash, task("active", "Ship it", list)),
        (OutboxOp::CalendarUpsert, PATH, event("Meet", day)),
        (OutboxOp::CalendarDelete, PATH, event("Meet", day)),
    ] {
        for id in ["g-1", "g-2"] {
            let fx = Fixture::new();
            fx.config();
            fx.note(rel, &raw);
            let record = fx.queue(op, PATH, id);
            let row = fx.drained(&record);
            let reason = row.last_error.clone().unwrap_or_default();
            assert!(
                reason.contains("note_ambiguous"),
                "{op:?} {rel} {id}: {row:?}"
            );
            held((row, fx.log()), &["g-1", "g-2", "Remove the wrong one"]);
            assert_eq!(fx.read(rel), raw);
        }
    }
}

#[test]
fn a_gone_item_leaves_a_note_with_two_different_ids_as_it_is() {
    let gone = "echo '{\"error\":{\"code\":404,\"message\":\"Not Found\"}}'; exit 1\n";
    let list = "googleTaskId: g-1\ngoogle_task_id: g-2\ngoogleTaskListId: list-7\n";
    let day = "calendarEventId: g-1\ncalendar_event_id: g-2\ncalendarId: main\n";
    let days = "calendarEventId: g-1\ncalendarId: main\ncalendar_id: project\n";
    let cancelled = format!("status: cancelled\n{day}");
    for (op, raw, other) in [
        (OutboxOp::Upsert, task("active", "Ship it", list), "g-2"),
        (OutboxOp::CalendarUpsert, event("Meet", day), "g-2"),
        (OutboxOp::CalendarUpsert, event("Meet", days), "project"),
        (OutboxOp::CalendarDelete, event("Meet", &cancelled), "g-2"),
    ] {
        let fx = Fixture::new();
        fx.config();
        fx.note(PATH, &raw);
        let record = fx.queue(op, PATH, "g-1");
        for now in [NOW, LATER] {
            fx.drain(&fx.gws("gws", gone), now);
        }
        let row = fx.record(&record.id);
        assert_eq!(row.status, OutboxStatus::RetryNeeded);
        assert_eq!(row.google_task_id, "g-1");
        let reason = row.last_error.unwrap();
        for needle in ["note_ambiguous", PATH, other, "Remove the wrong one"] {
            assert!(reason.contains(needle), "{needle}: {reason}");
        }
        assert_eq!(fx.read(PATH), raw);
        assert_eq!(fx.calls("insert"), 0);
    }
}

#[test]
fn a_request_is_held_while_its_note_gives_two_different_lists_or_calendars() {
    let lists = "googleTaskListId: list-7\ngoogle_task_list_id: list-8\n";
    let days = "calendarId: main\ncalendar_id: project\n";
    for (op, id) in [
        (OutboxOp::Upsert, ""),
        (OutboxOp::Upsert, "g-1"),
        (OutboxOp::Complete, "g-1"),
        (OutboxOp::Delete, "g-1"),
        (OutboxOp::CalendarUpsert, ""),
        (OutboxOp::CalendarUpsert, "g-1"),
        (OutboxOp::CalendarDelete, "g-1"),
    ] {
        let status = if op == OutboxOp::Complete {
            "done"
        } else {
            "active"
        };
        let calendar = op.is_calendar();
        let (key, names) = if calendar {
            ("calendarEventId", days)
        } else {
            ("googleTaskId", lists)
        };
        let link = if id.is_empty() {
            names.to_string()
        } else {
            format!("{key}: {id}\n{names}")
        };
        let raw = if calendar {
            event("Meet", &link)
        } else {
            task(status, "Ship it", &link)
        };
        let fx = Fixture::new();
        fx.config();
        // Only a deleted note asks for the delete of its task.
        let rel = if op == OutboxOp::Delete {
            TRASHED
        } else {
            PATH
        };
        fx.note(rel, &raw);
        let record = fx.queue(op, PATH, id);
        let row = fx.drained(&record);
        assert_eq!(fx.log(), "", "{op:?} {id}: {row:?}");
        let second = if calendar { "project" } else { "list-8" };
        held((row, fx.log()), &["note_ambiguous", rel, second]);
        assert_eq!(fx.read(rel), raw);
    }
}

#[test]
fn the_line_of_a_request_that_makes_no_item_does_not_name_the_list() {
    let fx = Fixture::new();
    let mut other = fx.queue(OutboxOp::Complete, COPY, "");
    other.google_task_list_id = Some("list-other".to_string());
    other.status = OutboxStatus::Synced;
    fx.store(&other);
    let extra = format!("googleTaskId: g-1\ngoogleTaskInsert: {}\n", other.id);
    fx.note(PATH, &task("active", "Ship it", &extra));
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-1");
    let run = (fx.drained(&record), fx.log());
    held(run, &["googleTaskListId", &other.id, "made no item"]);
}

#[test]
fn the_line_of_an_insert_that_did_not_run_does_not_name_the_list() {
    // The new item is not made yet, so g-2 is not in the list of that insert.
    // Once the insert may have run, g-2 can be its item, written by a person.
    for (error, list) in [
        (None, "list-7"),
        (Some(PROVIDER_OUTCOME_UNKNOWN), "list-other"),
    ] {
        let fx = Fixture::new();
        let waiting = fx.stored(fx.queue(OutboxOp::Upsert, COPY, ""), |record| {
            record.google_task_list_id = Some("list-other".to_string());
            record.last_error = error.map(str::to_string);
        });
        let extra = format!("googleTaskId: g-2\ngoogleTaskInsert: {}\n", waiting.id);
        fx.note(PATH, &task("done", "Ship it", &extra));
        let done = fx.queue(OutboxOp::Complete, PATH, "g-2");
        let ids = [done.id.clone()];
        let gws = Some(fx.gws("gws", OK));
        drain_counting(fx.work_path(), NOW.to_string(), gws, Some(&ids[..]), |_| {
            true
        })
        .unwrap();
        sent((fx.record(&done.id), fx.log()), &[list, "g-2"]);
    }
}

#[test]
fn the_line_of_an_unknown_insert_names_the_list_only_from_one_note() {
    // The original got a copy, and the person wrote the ID of another item into it.
    for original in [None, Some(COPY), Some(TRASHED)] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let insert = unknown(&fx, OutboxOp::Upsert);
        let extra = format!("googleTaskId: g-1\ngoogleTaskInsert: {}\n", insert.id);
        fx.note(PATH, &task("done", "Ship it", &extra));
        if let Some(rel) = original {
            fx.note(rel, &fx.with_line(&insert, ""));
        }
        let record = fx.queue(OutboxOp::Complete, PATH, "g-1");
        let ids = [record.id.clone()];
        let run = |now: &str| {
            let gws = Some(fx.gws("gws", OK));
            drain_counting(fx.work_path(), now.to_string(), gws, Some(&ids[..]), |_| {
                true
            })
            .unwrap()
        };
        let first = run(NOW);
        let Some(rel) = original else {
            sent((fx.record(&record.id), fx.log()), &["list-9", "g-1"]);
            continue;
        };
        assert_eq!(fx.log(), "", "no call");
        let reason = &first.unfinished[0].reason;
        for needle in ["note_ambiguous", PATH, rel, &insert.id, "googleTaskListId"] {
            assert!(reason.contains(needle), "{needle} is not in {reason}");
        }
        // The list in the note decides, whatever the line says.
        fx.set(PATH, "googleTaskListId", Some("list-7"));
        run(LATER);
        sent((fx.record(&record.id), fx.log()), &["list-7", "g-1"]);
    }
}

#[test]
fn an_event_is_not_deleted_while_its_id_answers_an_unknown_insert() {
    let moved = "tasks/done/new.md";
    for calendar in ["", "calendarId: c-9\n"] {
        for copy in [None, Some(COPY), Some(TRASHED)] {
            let case = format!("{calendar:?} {copy:?}");
            let fx = Fixture::new();
            fx.config();
            let insert = unknown(&fx, OutboxOp::CalendarUpsert);
            let line = format!("calendarEventInsert: {}\n", insert.id);
            let link = format!("status: cancelled\ncalendarEventId: g-1\n{calendar}{line}");
            let raw = event("Meet", &link);
            fx.note(moved, &raw);
            if let Some(rel) = copy {
                fx.note(rel, &event("Meet", &line));
            }
            let ledger = crate::calendar_sync::ledger_path(fx.work());
            let mut known = insert.clone();
            known.google_task_id = "g-1".to_string();
            crate::calendar_sync::remember_event(fx.work(), &known).unwrap();
            let record = fx.stored(fx.queue(OutboxOp::CalendarDelete, moved, "g-1"), |record| {
                record.calendar_id = Some("c-9".to_string());
            });
            // Only the delete is chosen, so the insert has not ended before it.
            let ids = [record.id.clone()];
            // It waits as well while the row of the insert cannot be read.
            let row = format!(".maru/today/outbox/{}.json", insert.id);
            let stored = fx.read(&row);
            fx.note(&row, "{");
            let gws = Some(fx.gws("gws", "echo '{}'\n"));
            let run = drain_counting(fx.work_path(), NOW.into(), gws, Some(&ids[..]), |_| true);
            assert_eq!(fx.log(), "", "{case}: no call");
            let reason = &run.unwrap().unfinished[0].reason;
            assert!(reason.contains(&insert.id), "{case}: {reason}");
            assert!(reason.contains("nothing was sent"), "{case}: {reason}");
            assert_eq!(fx.read(moved), raw);
            fx.note(&row, &stored);
            let gws = Some(fx.gws("gws", "echo '{}'\n"));
            let run = drain_counting(fx.work_path(), NOW.into(), gws, Some(&ids[..]), |_| true);
            assert_eq!(fx.log(), "", "{case}: no call");
            let reason = &run.unwrap().unfinished[0].reason;
            for needle in [
                "insert_waits",
                "g-1",
                moved,
                copy.unwrap_or(moved),
                &insert.id,
            ] {
                assert!(
                    reason.contains(needle),
                    "{case}: {needle} is not in {reason}"
                );
            }
            assert_eq!(fx.read(moved), raw);
            assert!(fs::read_to_string(&ledger).unwrap().contains("g-1"));

            // Without the line in the copy, the ID in the note ends the insert first.
            if let Some(rel) = copy {
                fx.note(rel, &event("Meet", ""));
            }
            for now in [LATER, "2026-07-22T12:00:00+09:00"] {
                fx.drain(&fx.gws("gws", "echo '{}'\n"), now);
            }
            for id in [&insert.id, &record.id] {
                let row = fx.record(id);
                assert_eq!(row.status, OutboxStatus::Synced, "{case}: {row:?}");
            }
            assert_eq!(fx.log().lines().count(), 1, "{case}: {}", fx.log());
            assert!(fx.log().contains("events delete") && fx.log().contains("c-9"));
            assert!(!fx.read(moved).contains("g-1"), "{case}");
            assert!(!fs::read_to_string(&ledger).unwrap().contains("g-1"));
        }
    }
}

#[test]
fn the_line_of_an_insert_that_made_nothing_does_not_name_the_list() {
    // Never sent, or refused by Google, and the line is still in the note. The person
    // then linked the note to a task of another list.
    let refused = "echo '{\"error\":{\"code\":400,\"message\":\"Invalid Value\"}}'; exit 1\n";
    for was_refused in [true, false] {
        for op in [OutboxOp::Complete, OutboxOp::Upsert] {
            let fx = Fixture::new();
            fx.note(PATH, &task("active", "Ship it", ""));
            let insert = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
                record.google_task_list_id = Some("list-other".to_string());
            });
            if was_refused {
                fx.drain(&fx.gws("gws", refused), NOW);
                let row = fx.record(&insert.id);
                assert!(row.last_error.unwrap().contains("Invalid Value"));
            }
            let extra = format!("googleTaskId: g-1\ngoogleTaskInsert: {}\n", insert.id);
            fx.note(PATH, &task("done", "Ship it", &extra));
            let record = fx.queue(op, PATH, "g-1");
            let _ = fs::remove_file(&fx.calls);
            let ids = [record.id.clone()];
            let gws = Some(fx.gws("gws", OK));
            let run = drain_counting(fx.work_path(), NOW.to_string(), gws, Some(&ids[..]), |_| {
                true
            })
            .unwrap();
            if op == OutboxOp::Complete {
                sent((fx.record(&record.id), fx.log()), &["list-7", "g-1"]);
                continue;
            }
            // A chosen request that is held is reported, not saved.
            let reason = &run.unfinished[0].reason;
            for needle in ["googleTaskListId", &insert.id, "made no item"] {
                assert!(reason.contains(needle), "{needle} is not in {reason}");
            }
            assert_eq!(fx.log(), "", "no call");
        }
    }
}

/// The line of a task insert is not about the event, so it does not hold the delete
/// of the event of the same note.
#[test]
fn an_unknown_task_insert_does_not_hold_the_delete_of_an_event() {
    let fx = Fixture::new();
    fx.config();
    let insert = unknown(&fx, OutboxOp::Upsert);
    let line = format!("googleTaskInsert: {}\n", insert.id);
    let moved = "tasks/done/new.md";
    fx.note(
        moved,
        &event(
            "Meet",
            &format!("status: cancelled\ncalendarEventId: g-1\n{line}"),
        ),
    );
    let record = fx.queue(OutboxOp::CalendarDelete, moved, "g-1");
    let ids = [record.id.clone()];
    let gws = Some(fx.gws("gws", "echo '{}'\n"));
    drain_counting(fx.work_path(), NOW.into(), gws, Some(&ids[..]), |_| true).unwrap();
    assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
    assert!(fx.log().contains("events delete"), "{}", fx.log());
    let text = fx.read(moved);
    assert!(text.contains(&line) && !text.contains("g-1"), "{text}");
}

/// An insert of the note at `PATH` that was sent from `MOVED`, where the note has
/// another list, and that Google refused. The line stays in it.
fn refused_after_a_move() -> (Fixture, OutboxRecord) {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    fx.rename(PATH, MOVED);
    let moved = fx.with_line(&record, "googleTaskListId: list-8\n");
    fx.note(MOVED, &moved);
    fx.drain(&fx.gws("gws", &gws_failure_script(429, "Quota")), NOW);
    let row = fx.record(&record.id);
    assert_eq!((fx.calls("insert"), fx.calls("list-8")), (1, 1));
    assert_eq!(row.sent_from.as_deref(), Some(MOVED), "{row:?}");
    assert!(fx.read(MOVED).contains(&record.id));
    // The person presses retry.
    let ids = Some(vec![record.id.clone()]);
    task_integrations_retry(fx.work_path(), ids, NOW.into()).unwrap();
    let _ = fs::remove_file(&fx.calls);
    (fx, record)
}

const MOVED: &str = "tasks/done/new.md";

#[test]
fn a_refused_insert_of_a_moved_note_does_not_take_the_item_at_its_old_path() {
    for list in ["", "googleTaskListId: list-3\n"] {
        for gone in [false, true] {
            let (fx, record) = refused_after_a_move();
            let link = format!("googleTaskId: g-other\n{list}");
            let other = task("active", "Another task", &link);
            fx.note(PATH, &other);
            if gone {
                fs::remove_file(fx.work().join(MOVED)).unwrap();
            }
            fx.drain(&fx.gws("gws", CREATED), LATER);
            assert_eq!(fx.log().matches("g-other").count(), 0, "{}", fx.log());
            assert_eq!(fx.read(PATH), other);
            let row = fx.record(&record.id);
            if gone {
                held((row, fx.log()), &["note_unclear", MOVED, &record.id]);
            } else {
                sent((row, fx.log()), &["tasks insert", "list-8", "Ship it"]);
                assert!(fx.read(MOVED).contains("googleTaskId: g-new"));
            }
        }
    }
}

#[test]
fn a_refused_insert_of_a_moved_note_goes_only_to_the_note_it_was_sent_for() {
    // Nothing took the old path.
    let (fx, record) = refused_after_a_move();
    fx.drain(&fx.gws("gws", CREATED), LATER);
    let row = fx.record(&record.id);
    sent((row, fx.log()), &["tasks insert", "list-8", "Ship it"]);
    assert!(fx.read(MOVED).contains("googleTaskId: g-new"));

    // Another note took the new one, and the line then says which note it is.
    for (title, link) in [
        ("Another task", ""),
        ("Another task", "googleTaskId: g-other\n"),
        ("Ship it", "googleTaskId: g-other\n"),
        ("Ship it", ""),
    ] {
        let (fx, record) = refused_after_a_move();
        let raw = task("active", title, link);
        fx.note(MOVED, &raw);
        fx.drain(&fx.gws("gws", CREATED), LATER);
        let row = fx.record(&record.id);
        held((row, fx.log()), &["note_unclear", MOVED, &record.id]);
        assert_eq!(fx.read(MOVED), raw);

        let back = "tasks/active/back.md";
        fx.note(back, &fx.with_line(&record, ""));
        fx.drain(&fx.gws("gws", CREATED), NEXT_DAY);
        sent((fx.record(&record.id), fx.log()), &["tasks insert"]);
        assert!(fx.read(back).contains("googleTaskId: g-new"));
        assert_eq!(fx.read(MOVED), raw);
    }
}

/// Two inserts of one note, the newer with the new title. Google refused the newer
/// one after the note had moved to `MOVED`. A copy is at the first path.
#[test]
fn a_newer_insert_that_was_sent_from_elsewhere_says_nothing_about_the_old_path() {
    let fx = Fixture::new();
    let raw = task("active", "Ship v2", "");
    fx.note(PATH, &raw);
    let titled = |title: &str| {
        fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.payload.as_mut().unwrap().title = title.to_string();
        })
    };
    let older = titled("Ship it");
    let newer = titled("Ship v2");
    let line = format!("googleTaskInsert: {}\n", newer.id);
    fx.rename(PATH, MOVED);
    fx.note(MOVED, &task("active", "Ship v2", &line));
    // One chosen request; the calls are counted over all runs.
    let one = |record: &OutboxRecord, body: &str, now: &str| {
        let ids = [record.id.clone()];
        task_integrations_retry(fx.work_path(), Some(ids.to_vec()), now.into()).unwrap();
        let gws = Some(fx.gws("gws", body));
        let outcome = drain_counting(fx.work_path(), now.into(), gws, Some(&ids[..]), |_| true);
        let left = outcome.unwrap().unfinished;
        left.first().map(|row| row.reason.clone())
    };
    one(&newer, &gws_failure_script(429, "Quota"), NOW);
    assert_eq!(fx.calls("insert"), 1);
    let refused = fx.record(&newer.id);
    assert_eq!(refused.sent_from.as_deref(), Some(MOVED), "{refused:?}");

    fx.note(PATH, &raw);
    let held = one(&older, CREATED, LATER).unwrap();
    assert!(held.contains("another title"), "{held}");
    assert_eq!(fx.calls("insert"), 1, "the copy was sent");
    assert_eq!(fx.read(PATH), raw);

    assert_eq!(one(&newer, CREATED, LATER), None);
    assert!(fx.read(MOVED).contains("googleTaskId: g-new"));
    assert!(one(&older, CREATED, NEXT_DAY).is_some());
    assert_eq!(fx.calls("insert"), 2, "the refused call and its retry");
    assert_eq!(fx.read(PATH), raw);
}

/// The path lease has the note that a refused insert was sent from, also outside
/// the task folder.
#[test]
fn a_refused_event_of_a_moved_note_does_not_stop_the_next_run() {
    let (first, moved) = ("calendar/a.md", "calendar/b.md");
    let fx = Fixture::new();
    fx.config();
    let record = fx.queue(OutboxOp::CalendarUpsert, first, "");
    let line = format!("calendarEventInsert: {}\n", record.id);
    fx.note(moved, &event("Meet", &line));
    fx.drain(&fx.gws("gws", &gws_failure_script(429, "Quota")), NOW);
    let row = fx.record(&record.id);
    assert_eq!(row.sent_from.as_deref(), Some(moved), "{row:?}");
    assert!(fx.read(moved).contains(&record.id));

    let ids = Some(vec![record.id.clone()]);
    task_integrations_retry(fx.work_path(), ids, NOW.into()).unwrap();
    let _ = fs::remove_file(&fx.calls);
    fx.drain(&fx.gws("gws", CREATED), LATER);
    sent((fx.record(&record.id), fx.log()), &["events insert"]);
    assert!(fx.read(moved).contains("calendarEventId: g-new"));
}

#[test]
fn a_refused_insert_keeps_the_note_that_moved_during_the_call() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    // Another task takes the first path at once.
    let other = task("active", "Another task", "googleTaskId: g-other\n");
    fx.note("other.txt", &other);
    let body = format!(
        "(cd '{}' && mkdir -p tasks/done && mv {PATH} {MOVED} && cp other.txt {PATH})\n{}",
        fx.work().display(),
        gws_failure_script(429, "Quota"),
    );
    fx.drain(&fx.gws("gws", &body), NOW);
    let row = fx.record(&record.id);
    assert_eq!(fx.calls("insert"), 1);
    assert_eq!(row.task_path, PATH, "the queued path stays");
    assert_eq!(row.sent_from.as_deref(), Some(PATH), "{row:?}");
    assert!(fx.read(MOVED).contains(&record.id));

    let ids = Some(vec![record.id.clone()]);
    task_integrations_retry(fx.work_path(), ids, NOW.into()).unwrap();
    let _ = fs::remove_file(&fx.calls);
    fx.drain(&fx.gws("gws", CREATED), LATER);
    sent((fx.record(&record.id), fx.log()), &["tasks insert"]);
    assert!(fx.read(MOVED).contains("googleTaskId: g-new"));
    assert_eq!(fx.read(PATH), other);
}

/// A value that starts with `@` is no YAML without quotes.
#[test]
fn a_new_id_is_written_next_to_the_quoted_default_list() {
    let fx = Fixture::new();
    let list = "googleTaskListId: \"@default\"\n";
    fx.note(PATH, &task("active", "Ship it", list));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    fx.drain(&fx.gws("gws", CREATED), NOW);
    sent(
        (fx.record(&record.id), fx.log()),
        &["tasks insert", "@default"],
    );
    let raw = fx.read(PATH);
    assert!(
        raw.contains("googleTaskId: g-new") && raw.contains(list),
        "{raw}"
    );
    assert!(!raw.contains(&record.id), "{raw}");
}

#[test]
fn a_deleted_event_keeps_an_id_that_came_during_the_call_for_an_unknown_insert() {
    let moved = "calendar/new.md";
    let gone = |code| format!("echo '{{\"error\":{{\"code\":{code}}}}}'; exit 1\n");
    for reply in ["echo '{}'\n".to_string(), gone(404), gone(410)] {
        for damaged in [false, true] {
            let case = format!("{reply} {damaged}");
            let fx = Fixture::new();
            fx.config();
            let insert = unknown(&fx, OutboxOp::CalendarUpsert);
            let line = format!("calendarEventInsert: {}\n", insert.id);
            let cancelled = "status: cancelled\ncalendarEventId: g-1\n";
            fx.note(PATH, &event("Old", cancelled));
            fx.note(moved, &event("Meet", &line));
            let ledger = crate::calendar_sync::ledger_path(fx.work());
            let mut known = insert.clone();
            known.google_task_id = "g-1".to_string();
            crate::calendar_sync::remember_event(fx.work(), &known).unwrap();
            let record = fx.queue(OutboxOp::CalendarDelete, PATH, "g-1");
            // The person writes the ID of the event into the note of the insert.
            let answer = event("Meet", &format!("calendarEventId: g-1\n{line}"));
            fx.note("answer", &answer);
            let row = format!(".maru/today/outbox/{}.json", insert.id);
            let stored = fx.read(&row);
            let mut edit = format!("cp answer {moved}");
            if damaged {
                edit.push_str(&format!(" && echo '{{' > '{row}'"));
            }
            let ids = [record.id.clone()];
            let gws = Some(during(&fx, &edit, &reply));
            drain_counting(fx.work_path(), NOW.into(), gws, Some(&ids[..]), |_| true).unwrap();
            assert_eq!(fx.calls("events delete"), 1, "{case}");
            assert_eq!(fx.read(moved), answer, "{case}");
            // No note was changed before every one was judged.
            assert_eq!(fx.read(PATH), event("Old", cancelled), "{case}");
            assert!(fs::read_to_string(&ledger).unwrap().contains("g-1"));
            let kept = fx.record(&record.id);
            assert_eq!(kept.status, OutboxStatus::RetryNeeded, "{case}");
            let reason = kept.last_error.unwrap();
            assert!(reason.contains(&insert.id), "{case}: {reason}");
            assert!(reason.contains("keeps the link"), "{case}: {reason}");
            assert!(!reason.contains("nothing was sent"), "{case}: {reason}");

            // The ID answers the insert, and the delete does not follow it there.
            fx.note(&row, &stored);
            fx.note(PATH, &event("Old", "status: cancelled\n"));
            for now in [LATER, NEXT_DAY] {
                fx.drain(&fx.gws("gws", &reply), now);
            }
            assert_eq!(fx.record(&insert.id).status, OutboxStatus::Synced, "{case}");
            let note = fx.read(moved);
            assert!(note.contains("calendarEventId: g-1"), "{case}: {note}");
            assert!(note.contains("calendarId: c-9"), "{case}: {note}");
            assert_eq!(fx.calls("c-9"), 0, "{case}: {}", fx.log());
        }
    }
}

/// The ID that came during the call belongs to an insert into another calendar, which
/// got the same one. Its note says so by its line, or is not known without it.
#[test]
fn a_deleted_event_keeps_the_id_of_an_insert_into_another_calendar() {
    let new = "calendar/new.md";
    for with_line in [false, true] {
        let fx = Fixture::new();
        fx.config();
        let insert = fx.stored(unknown(&fx, OutboxOp::CalendarUpsert), |record| {
            record.google_task_id = "g-1".to_string();
            record.link_pending = Some(true);
            record.status = OutboxStatus::RetryNeeded;
            record.next_retry_at = Some(NEXT_DAY.to_string());
            record.last_error = Some("write_back_failed: busy".to_string());
        });
        let line = format!("calendarEventInsert: {}\n", insert.id);
        let cancelled = "status: cancelled\ncalendarEventId: g-1\n";
        fx.note(
            PATH,
            &event("Old", &format!("{cancelled}calendarId: primary\n")),
        );
        fx.note(new, &event("Meet", &line));
        let ledger = crate::calendar_sync::ledger_path(fx.work());
        crate::calendar_sync::remember_event(fx.work(), &insert).unwrap();
        let record = fx.queue(OutboxOp::CalendarDelete, PATH, "g-1");
        let kept_line = if with_line { &line } else { "" };
        let answer = event("Meet", &format!("calendarEventId: g-1\n{kept_line}"));
        fx.note("answer", &answer);
        let old = fx.read(PATH);
        let ids = [record.id.clone()];
        let gws = Some(during(&fx, &format!("cp answer {new}"), "echo '{}'\n"));
        drain_counting(fx.work_path(), NOW.into(), gws, Some(&ids[..]), |_| true).unwrap();
        assert_eq!(fx.calls("events delete"), 1, "{with_line}: {}", fx.log());
        assert_eq!(fx.read(new), answer, "{with_line}");
        assert_eq!(fx.read(PATH), old, "{with_line}");
        assert!(fs::read_to_string(&ledger).unwrap().contains("g-1"));
        let row = fx.record(&record.id);
        assert_eq!(row.status, OutboxStatus::RetryNeeded, "{with_line}");
        let reason = row.last_error.unwrap();
        for needle in [new, &insert.id, "c-9", "keeps the link"] {
            assert!(reason.contains(needle), "{with_line} {needle}: {reason}");
        }
        assert!(!reason.contains("nothing was sent"), "{reason}");
    }
}

/// The line in the note proves nothing about the list, so another insert that got the
/// same ID in another list still counts.
#[test]
fn a_line_that_proves_nothing_does_not_hide_an_insert_into_another_list() {
    for op in [OutboxOp::Complete, OutboxOp::Reopen] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let refused = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.status = OutboxStatus::AuthBlocked;
            record.last_error = Some("{\"error\":{\"code\":400}}".to_string());
        });
        let got = fx.stored(fx.queue(OutboxOp::Upsert, MOVED, ""), |record| {
            record.google_task_id = "g-1".to_string();
            record.google_task_list_id = Some("list-b".to_string());
            record.link_pending = Some(true);
            record.status = OutboxStatus::RetryNeeded;
            record.next_retry_at = Some(NEXT_DAY.to_string());
        });
        let status = if op == OutboxOp::Complete {
            "done"
        } else {
            "active"
        };
        let raw = fx.with_line(&refused, "googleTaskId: g-1\n");
        fx.note(
            PATH,
            &raw.replace("status: active", &format!("status: {status}")),
        );
        let record = fx.queue(op, PATH, "g-1");
        let gws = Some(fx.gws("gws", OK));
        let ids = [record.id.clone()];
        let run = drain_counting(fx.work_path(), NOW.into(), gws, Some(&ids[..]), |_| true);
        let left = run.unwrap().unfinished;
        assert_eq!(fx.log(), "", "{op:?}");
        for needle in [PATH, "list-b", &got.id, "googleTaskListId"] {
            assert!(
                left[0].reason.contains(needle),
                "{needle}: {}",
                left[0].reason
            );
        }
    }
}

/// Without its list in the note, a later completion would go to the default list.
#[test]
fn a_copy_that_comes_during_an_update_does_not_lose_the_list() {
    for list in ["", "googleTaskListId: list-7\n"] {
        let fx = Fixture::new();
        let raw = task("active", "Ship it", &format!("googleTaskId: g-1\n{list}"));
        fx.note(PATH, &raw);
        let record = fx.queue(OutboxOp::Upsert, PATH, "g-1");
        fx.drain(&during(&fx, &format!("cp {PATH} {COPY}"), OK), NOW);
        let row = fx.record(&record.id);
        assert_eq!((fx.read(PATH), fx.read(COPY)), (raw.clone(), raw));
        if !list.is_empty() {
            // Nothing is left to write.
            assert_eq!(row.status, OutboxStatus::Synced, "{:?}", row.last_error);
            continue;
        }
        assert_eq!(row.status, OutboxStatus::RetryNeeded);
        let reason = row.last_error.unwrap();
        for needle in [PATH, COPY, "googleTaskListId: list-7"] {
            assert!(reason.contains(needle), "{needle}: {reason}");
        }

        fs::remove_file(fx.work().join(COPY)).unwrap();
        fx.drain(&fx.gws("gws", OK), LATER);
        assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
        assert!(fx.read(PATH).contains("googleTaskListId: list-7"));
        assert_eq!((fx.calls("patch"), fx.calls("insert")), (2, 0));
    }
}

/// The copy is the only note that can be read, but not the note of the item.
#[test]
fn a_note_damaged_during_an_update_does_not_give_its_list_to_a_copy() {
    for (op, raw, copy, container) in [
        (
            OutboxOp::Upsert,
            task("active", "Ship it", "googleTaskId: g-1\n"),
            COPY,
            "googleTaskListId: list-7",
        ),
        (
            OutboxOp::CalendarUpsert,
            event("Meet", "calendarEventId: g-1\n"),
            "calendar/copy.md",
            "calendarId: ",
        ),
    ] {
        let fx = Fixture::new();
        fx.config();
        fx.note(PATH, &raw);
        let record = fx.queue(op, PATH, "g-1");
        let broken = raw.replacen("---\n", "---\nbad: [\n", 1);
        fx.note("broken", &broken);
        fs::create_dir_all(fx.work().join("calendar")).unwrap();
        let edit = format!("cp {PATH} {copy} && cp broken {PATH}");
        fx.drain(&during(&fx, &edit, OK), NOW);
        let row = fx.record(&record.id);
        assert_eq!(row.status, OutboxStatus::RetryNeeded);
        let reason = row.last_error.unwrap();
        assert!(reason.contains(PATH), "{reason}");
        assert!(!reason.contains("nothing was sent"), "{reason}");

        // No second call before the note can be read.
        fx.drain(&fx.gws("gws", OK), LATER);
        assert_eq!(fx.calls("patch"), 1);
        assert_eq!((fx.read(PATH), fx.read(copy)), (broken, raw.clone()));

        fs::remove_file(fx.work().join(copy)).unwrap();
        fx.note(PATH, &raw);
        fx.drain(&fx.gws("gws", OK), NEXT_DAY);
        assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
        assert!(fx.read(PATH).contains(container), "{}", fx.read(PATH));
        assert_eq!(fx.calls("insert"), 0);
    }
}

/// The line in the trash keeps the request, and the moved note keeps its line too.
/// Once the trash has none, that line leads to the moved note.
#[test]
fn a_refused_insert_goes_to_its_moved_note_once_the_trash_has_no_line() {
    const MOVED: &str = "tasks/done/moved.md";
    let busy = "echo '{\"error\":{\"code\":429,\"message\":\"Quota exceeded\"}}'; exit 1\n";
    for reply in [refused("Invalid Value"), busy.to_string()] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = fx.queue(OutboxOp::Upsert, PATH, "");
        let edit = format!(
            "mkdir -p .maru/trash/tasks tasks/done && cp {PATH} {TRASHED} && mv {PATH} {MOVED}"
        );
        fx.drain(&during(&fx, &edit, &reply), NOW);
        assert_eq!(fx.record(&record.id).sent_from.as_deref(), Some(PATH));
        assert!(fx.read(MOVED).contains(&record.id));

        fs::remove_file(fx.work().join(TRASHED)).unwrap();
        fx.note(PATH, &task("active", "Another task", ""));
        let row = fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
        sent((fx.drained(&row), fx.log()), &["tasks insert", "Ship it"]);
        assert!(fx.read(MOVED).contains("googleTaskId: g-1"));
        assert!(!fx.read(PATH).contains("googleTaskId"));
    }
}

/// A person took the line out of the moved note. The first path has another task with
/// the same title by then. The request waits for its line, also when Maru could read
/// it once.
#[test]
fn a_refused_insert_is_not_sent_from_a_note_that_is_not_known() {
    const MOVED: &str = "tasks/done/moved.md";
    const OTHER: &str = "tasks/done/other.md";
    let one_line = "{title: Ship it, status: active, googleTaskInsert: ID}";
    for (header, unreadable) in [
        (one_line, false),
        // The header cannot be read, whatever its text says. Nor can one with these
        // line endings.
        ("status: active\ngoogleTaskInsert: ID\r", false),
        (
            "status: active\ntitle: [Ship it\ngoogleTaskInsert: ID",
            false,
        ),
        (
            "  status: active\n  title: [Ship it\n  googleTaskInsert: ID",
            false,
        ),
        // Another note cannot be read, and may have the line too.
        (one_line, true),
    ] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = fx.queue(OutboxOp::Upsert, PATH, "");
        let mut raw = format!("---\n{header}\n---\n# Ship it\n").replace("ID", &record.id);
        if raw.contains('\r') {
            raw = raw.replace('\r', "").replace('\n', "\r\n");
        }
        fs::write(fx.work().join("saved.txt"), &raw).unwrap();
        let mut edit = format!("mkdir -p tasks/done && rm {PATH} && mv saved.txt {MOVED}");
        if unreadable {
            edit += &format!(" && printf '\\377' > {OTHER}");
        }
        fx.drain(&during(&fx, &edit, &refused("Invalid Value")), NOW);
        assert_eq!(fx.read(MOVED), raw);
        let sent_from = fx.record(&record.id).sent_from;
        assert_eq!(sent_from.as_deref(), Some(PATH), "{header}");
        fx.note(OTHER, &task("active", "Another task", ""));

        let other = task("active", "Ship it", "due: 2026-08-01\n");
        fx.note(PATH, &other);
        fx.note(MOVED, &task("active", "Ship it", ""));
        let again = |fx: &Fixture| {
            fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
            (fx.drained(&record), fx.log())
        };
        held(again(&fx), &[&format!("googleTaskInsert: {}", record.id)]);
        assert_eq!(fx.read(PATH), other);
        fx.set(MOVED, "googleTaskInsert", Some(&record.id));
        sent(again(&fx), &["tasks insert", "Ship it"]);
        assert!(fx.read(MOVED).contains("googleTaskId: g-1"), "{header}");
        assert_eq!(fx.read(PATH), other);
    }
}

/// The note moved during the call and left a copy with its title. Both keep the line
/// until a person says which of them is the item.
#[test]
fn a_refused_insert_is_not_sent_from_a_copy_at_the_path_of_the_call() {
    const LAST: &str = "tasks/active/last.md";
    for sent_from in [PATH, MOVED] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = fx.queue(OutboxOp::Upsert, PATH, "");
        if sent_from != PATH {
            fx.rename(PATH, sent_from);
            fx.note(sent_from, &fx.with_line(&record, ""));
        }
        let line = format!("googleTaskInsert: {}\n", record.id);
        let copy = |line: &str| task("active", "Ship it", &format!("due: 2026-08-01\n{line}"));
        fs::write(fx.work().join("copy.txt"), copy(&line)).unwrap();
        let edit = format!("mv {sent_from} {LAST} && mv copy.txt {sent_from}");
        fx.drain(&during(&fx, &edit, &refused("Invalid Value")), NOW);
        assert_eq!(fx.read(sent_from), copy(&line));
        assert!(fx.read(LAST).contains(&record.id));
        assert_eq!(fx.record(&record.id).sent_from.as_deref(), Some(sent_from));

        let again = || {
            fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
            (fx.drained(&record), fx.log())
        };
        held(again(), &[line.trim_end(), LAST, sent_from]);
        fx.set(sent_from, "googleTaskInsert", None);
        sent(again(), &["tasks insert", "Ship it"]);
        assert!(fx.read(LAST).contains("googleTaskId: g-1"));
        assert_eq!(fx.read(sent_from), copy(""));
    }
}

/// The line must not stay in the copy alone because only that write failed.
#[test]
#[cfg(unix)]
fn a_refused_insert_is_not_sent_from_a_copy_that_could_not_be_written() {
    use std::os::unix::fs::PermissionsExt;
    const LAST: &str = "tasks/done/last.md";
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let edit = format!(
        "mkdir -p tasks/done && mv {PATH} {LAST} && cp {LAST} {PATH} && chmod 500 tasks/active"
    );
    fx.drain(&during(&fx, &edit, &refused("Invalid Value")), NOW);
    let open = fs::Permissions::from_mode(0o700);
    fs::set_permissions(fx.work().join("tasks/active"), open).unwrap();
    fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
    held((fx.drained(&record), fx.log()), &[PATH, LAST, &record.id]);
}

/// The original is live and a copy with the line is in the trash. The copy that a
/// person restores is not the item of the refused insert.
#[test]
fn a_refused_insert_is_not_sent_from_a_restored_copy() {
    const DELETED: &str = ".maru/trash/tasks/copy.md";
    const RESTORED: &str = "tasks/active/copy.md";
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let edit = format!("mkdir -p .maru/trash/tasks && cp {PATH} {DELETED}");
    fx.drain(&during(&fx, &edit, &refused("Invalid Value")), NOW);
    fx.rename(DELETED, RESTORED);
    fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
    held(
        (fx.drained(&record), fx.log()),
        &[PATH, RESTORED, &record.id],
    );
}

/// The note lost its line during the call, and another one mentions the request or
/// cannot be read. Neither leads to the note.
#[test]
fn a_refused_insert_without_its_line_waits_for_it() {
    const OTHER: &str = "tasks/done/other.md";
    for damaged in [
        "---\r\ntitle: Ship it\r\nstatus: active\r\n---\r\ngoogleTaskInsert: ID\r\n",
        "---\ntitle: [Ship it\nstatus: active\n---\ngoogleTaskInsert: ID\n",
        "---\ntitle: [Ship it\nabout: |\n  googleTaskInsert: ID\n---\n# Ship it\n",
        "",
    ] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = fx.queue(OutboxOp::Upsert, PATH, "");
        fs::write(fx.work().join("saved.txt"), task("active", "Ship it", "")).unwrap();
        let mut bytes = damaged.replace("ID", &record.id).into_bytes();
        if bytes.is_empty() {
            bytes.push(0xff);
        }
        fs::write(fx.work().join("other.txt"), bytes).unwrap();
        let edit = format!("mkdir -p tasks/done && mv saved.txt {PATH} && mv other.txt {OTHER}");
        fx.drain(&during(&fx, &edit, &refused("Invalid Value")), NOW);
        assert_eq!(fx.record(&record.id).sent_from.as_deref(), Some(PATH));

        let other = task("active", "Ship it", "due: 2026-08-01\n");
        fx.note(OTHER, &other);
        let again = |fx: &Fixture| {
            fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
            (fx.drained(&record), fx.log())
        };
        held(again(&fx), &[&format!("googleTaskInsert: {}", record.id)]);
        fx.set(PATH, "googleTaskInsert", Some(&record.id));
        sent(again(&fx), &["tasks insert", "Ship it"]);
        assert!(fx.read(PATH).contains("googleTaskId: g-1"));
        assert_eq!(fx.read(OTHER), other);
    }
}

/// The person wrote the ID of a waiting request into two notes.
#[test]
fn an_id_in_two_notes_does_not_end_a_request_that_owes_its_list() {
    let fx = Fixture::new();
    let record = fx.owed();
    let raw = task("active", "Ship it", "googleTaskId: g-9\n");
    fx.note(PATH, &raw);
    fx.note(COPY, &raw);
    let row = fx.drained(&record);
    held((row, fx.log()), &[PATH, COPY, "googleTaskListId: list-7"]);
    assert_eq!((fx.read(PATH), fx.read(COPY)), (raw.clone(), raw));
    // The same answer again is not written, so it puts off no later try.
    let stored = fx.bytes(&record.id);
    let missing = fx.work().join("no-gws").display().to_string();
    for gws in [missing, fx.gws("gws", CREATED)] {
        fx.run(&gws, NEXT_DAY);
        assert_eq!(fx.bytes(&record.id), stored);
    }

    fs::remove_file(fx.work().join(COPY)).unwrap();
    let row = fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
    settled((fx.drained(&row), fx.log()));
    assert!(fx.read(PATH).contains("googleTaskListId: list-7"));
}

/// The original is in the trash, and a new task has its path. The request of the
/// original does not create that task in its own list.
#[test]
fn an_insert_of_a_deleted_note_is_not_sent_for_the_next_task_at_its_path() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let first = fx.queue(OutboxOp::Upsert, PATH, "");
    fx.rename(PATH, TRASHED);
    let raw = task("active", "Ship v2", "");
    fx.note(PATH, &raw);
    let second = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
        record.payload.as_mut().unwrap().title = "Ship v2".to_string();
        record.google_task_list_id = Some("list-2".to_string());
    });
    let gws = fx.gws("gws", CREATED);
    let reason = fx.held_alone(&gws, NOW, &first);
    for needle in ["another title", PATH, &first.id] {
        assert!(reason.contains(needle), "{reason}");
    }
    fx.drain_ids(&gws, NOW, &[&second.id]).unwrap();
    assert_eq!((fx.calls("insert"), fx.calls("list-2")), (1, 1));
    assert_eq!(fx.record(&second.id).status, OutboxStatus::Synced);

    // The note has its item now, and the first request ends as an update of that one.
    fx.drain(&fx.gws("gws", CREATED), LATER);
    assert_eq!(fx.record(&first.id).status, OutboxStatus::Synced);
    assert_eq!((fx.calls("insert"), fx.calls("patch")), (1, 1));
    assert_eq!((fx.calls("list-2"), fx.calls("list-7")), (2, 0));
    assert!(!fx.log().contains("\"Ship it\""), "{}", fx.log());
    assert!(fx.read(TRASHED).contains("Ship it"));
}

/// The older request did not make the item of the note, so its own list says nothing
/// about where that is. No list in the note stands for the default one.
#[test]
fn an_older_insert_does_not_update_the_next_task_in_its_own_list() {
    for own in [Some("list-7"), Some("@default"), None] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let first = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.google_task_list_id = own.map(str::to_string);
        });
        fx.note(PATH, &task("active", "Ship v2", ""));
        let second = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.payload.as_mut().unwrap().title = "Ship v2".to_string();
            record.google_task_list_id = None;
        });
        let gws = fx.gws("gws", CREATED);
        fx.held_alone(&gws, NOW, &first);
        fx.drain_ids(&gws, NOW, &[&second.id]).unwrap();
        let made = fx.read(PATH);
        assert!(!made.contains("googleTaskListId"), "{made}");

        if own == Some("list-7") {
            let reason = fx.held_alone(&gws, LATER, &first);
            for needle in ["container_unknown", PATH, "googleTaskListId", "list-7"] {
                assert!(reason.contains(needle), "{reason}");
            }
            assert_eq!((fx.calls("patch"), fx.read(PATH)), (0, made));
            fx.set(PATH, "googleTaskListId", Some("@default"));
        }
        fx.drain_ids(&gws, NEXT_DAY, &[&first.id]).unwrap();
        assert_eq!(fx.record(&first.id).status, OutboxStatus::Synced);
        assert_eq!((fx.calls("insert"), fx.calls("patch")), (1, 1));
        assert_eq!((fx.calls("@default"), fx.calls("list-7")), (2, 0));
    }
}

/// A refusal without the banner of gws is tried again by itself, the other one is not.
#[test]
fn a_request_for_the_note_of_a_refused_insert_waits_for_it() {
    for reply in [refused("Invalid Value"), gws_failure_script(429, "Quota")] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let first = fx.queue(OutboxOp::Upsert, PATH, "");
        fx.drain(&fx.gws("gws", &reply), NOW);
        let kept = fx.read(PATH);
        assert!(kept.contains(&first.id), "{kept}");

        let second = fx.queue(OutboxOp::Upsert, PATH, "");
        let _ = fs::remove_file(&fx.calls);
        let gws = fx.gws("gws", CREATED);
        let reason = fx.held_alone(&gws, LATER, &second);
        for needle in ["insert_waits", PATH, &first.id] {
            assert!(reason.contains(needle), "{reason}");
        }
        assert_eq!(fx.read(PATH), kept);
    }
}

#[test]
fn a_refused_event_without_its_line_is_left_to_the_scan() {
    let rel = "calendar/meet.md";
    let fx = Fixture::new();
    fx.config();
    let raw = event("Meet", "");
    fx.note(rel, &raw);
    let record = fx.queue(OutboxOp::CalendarUpsert, rel, "");
    fx.drain(&fx.gws("gws", &gws_failure_script(429, "Quota")), NOW);
    assert!(fx.read(rel).contains(&record.id));

    // An editor saved older text.
    fx.note(rel, &raw);
    let ids = Some(vec![record.id.clone()]);
    task_integrations_retry(fx.work_path(), ids, NOW.into()).unwrap();
    let _ = fs::remove_file(&fx.calls);
    settled((fx.drained(&record), fx.log()));
    assert_eq!(fx.read(rel), raw);
}

/// During the call the original went to the trash, with a header that Maru cannot
/// read, and a copy has the line. Once both have lost it, no note has the request.
#[test]
fn a_refused_insert_is_not_sent_from_the_copy_of_a_deleted_note() {
    for reply in [refused("Invalid Value"), gws_failure_script(429, "Quota")] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = fx.queue(OutboxOp::Upsert, PATH, "");
        let edit = format!(
            "mkdir -p .maru/trash/tasks && cp {PATH} {COPY} && sed 's/^status.*/bad: [/' {PATH} > {TRASHED} && rm {PATH}"
        );
        fx.drain(&during(&fx, &edit, &reply), NOW);
        let copy = task("active", "Ship it", "");
        fx.note(COPY, &copy);
        fx.note(TRASHED, &copy);
        let ids = Some(vec![record.id.clone()]);
        task_integrations_retry(fx.work_path(), ids, NOW.into()).unwrap();
        let _ = fs::remove_file(&fx.calls);
        let line = format!("googleTaskInsert: {}", record.id);
        held((fx.drained(&record), fx.log()), &["note_unclear", &line]);
        assert_eq!(fx.read(COPY), copy);
    }
}

#[test]
fn the_scanned_folders_are_searched_once_per_root() {
    use std::cell::Cell;
    thread_local!(static COMPARED: Cell<usize> = const { Cell::new(0) });
    #[derive(Clone, Eq, Hash)]
    struct Root(usize);
    impl PartialEq for Root {
        fn eq(&self, other: &Self) -> bool {
            COMPARED.with(|count| count.set(count.get() + 1));
            self.0 == other.0
        }
    }
    for count in [50, 400] {
        // Every second folder is scanned, and every one is named again without it.
        let once = (0..count).map(|root| (Root(root), root % 2 == 0));
        let again = (0..count).map(|root| (Root(root), false));
        let roots: Vec<_> = once.chain(again).collect();
        COMPARED.with(|compared| compared.set(0));
        let scanned = send_gate::scanned_roots(&roots);
        let compared = COMPARED.with(Cell::get);
        let expected: Vec<_> = roots.iter().map(|(root, _)| root.0 % 2 == 0).collect();
        assert_eq!(scanned, expected);
        assert!(compared <= 2 * roots.len(), "{compared} for {count}");
    }
}
