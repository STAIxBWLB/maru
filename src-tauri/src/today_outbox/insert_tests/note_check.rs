//! A queued request is checked against the notes right before it is sent (#790).
//! Each test covers rows of the tables in the issue.

use super::*;

pub(super) const PATH: &str = "tasks/active/task.md";
const OK: &str = "echo '{\"id\":\"g-1\"}'\n";
const CONFIG: &str = "task_management:\n  timezone: Asia/Seoul\n  google:\n    calendar:\n      default_calendar: main\n      calendars:\n        main: { id: c-main, label: Main }\n      read_only:\n        shared: { id: c-shared, label: Shared }\n";

/// A task note; `extra` holds more header lines.
pub(super) fn task(status: &str, title: &str, extra: &str) -> String {
    format!("---\nstatus: {status}\n{extra}---\n# {title}\n")
}

/// A note that gives an event.
pub(super) fn event(title: &str, extra: &str) -> String {
    format!("---\ntitle: {title}\ncalendarStart: 2026-07-22T10:00:00+09:00\n{extra}---\n")
}

impl Fixture {
    pub(super) fn queue(&self, op: OutboxOp, rel: &str, id: &str) -> OutboxRecord {
        let calendar = op.is_calendar();
        enqueue_record(
            self.work(),
            OutboxRecordDraft {
                op,
                task_path: rel.to_string(),
                google_task_id: id.to_string(),
                google_task_list_id: (!calendar).then(|| "list-7".to_string()),
                payload: (op == OutboxOp::Upsert).then(|| UpsertPayload {
                    title: "Ship it".to_string(),
                    notes: format!("File: {rel}"),
                    due: None,
                }),
                status: OutboxStatus::Ready,
                web_action_id: None,
                calendar_id: calendar.then(|| "c-main".to_string()),
                calendar: (op == OutboxOp::CalendarUpsert).then(|| CalendarPayload {
                    summary: "Meet".to_string(),
                    start_iso: "2026-07-22T10:00:00+09:00".to_string(),
                    end_iso: "2026-07-22T11:00:00+09:00".to_string(),
                    time_zone: "Asia/Seoul".to_string(),
                }),
            },
            NOW,
        )
        .unwrap()
    }

    pub(super) fn config(&self) {
        self.note("workspace.config.yaml", CONFIG);
    }

    /// Queues one request, drains once and returns the row with the calls made.
    fn once(&self, op: OutboxOp, id: &str) -> (OutboxRecord, String) {
        let queued = self.queue(op, PATH, id);
        let row = self.drained(&queued);
        (row, self.log())
    }

    pub(super) fn drained(&self, queued: &OutboxRecord) -> OutboxRecord {
        let _ = fs::remove_file(&self.calls);
        self.drain(&self.gws("gws", OK), NOW);
        let row = self.record(&queued.id);
        assert_eq!(row.task_path, queued.task_path, "the queued path stays");
        assert_eq!(row.payload, queued.payload, "the queued text stays");
        assert_eq!(row.calendar, queued.calendar, "the queued event stays");
        row
    }

    pub(super) fn log(&self) -> String {
        fs::read_to_string(&self.calls).unwrap_or_default()
    }
}

#[track_caller]
pub(super) fn settled((row, log): (OutboxRecord, String)) {
    assert_eq!(row.status, OutboxStatus::Synced, "{:?}", row.last_error);
    assert_eq!(log, "", "no call");
}

#[track_caller]
pub(super) fn sent((row, log): (OutboxRecord, String), needles: &[&str]) {
    assert_eq!(row.status, OutboxStatus::Synced, "{:?}", row.last_error);
    assert_eq!(log.lines().count(), 1, "{log}");
    for needle in needles {
        assert!(log.contains(needle), "{needle} is not in {log}");
    }
}

#[track_caller]
pub(super) fn held((row, log): (OutboxRecord, String), needles: &[&str]) {
    assert_eq!(log, "", "no call");
    assert_ne!(row.status, OutboxStatus::Synced);
    let text = row.last_error.expect("a held row says why");
    for needle in needles {
        assert!(text.contains(needle), "{needle} is not in {text}");
    }
}

#[test]
fn an_update_sends_the_text_the_note_has_now() {
    let fx = Fixture::new();
    fx.note(
        PATH,
        &task("active", "Ship v2", "googleTaskId: g-1\ndue: 2026-08-01\n"),
    );
    sent(
        fx.once(OutboxOp::Upsert, "g-1"),
        &["Ship v2", "2026-08-01T00:00:00.000Z", "list-7", "g-1"],
    );
}

#[test]
fn an_update_finds_its_note_outside_the_recorded_folder() {
    for rel in ["tasks/archive/2026/task.md", "calendar/task.md"] {
        let fx = Fixture::new();
        fx.note(rel, &task("active", "Ship it", "google_task_id: g-1\n"));
        sent(
            fx.once(OutboxOp::Upsert, "g-1"),
            &[&format!("File: {rel}"), "g-1"],
        );
    }
}

#[test]
fn a_removed_link_ends_a_task_request() {
    for op in [OutboxOp::Upsert, OutboxOp::Complete, OutboxOp::Reopen] {
        for extra in ["", "googleTaskId: g-other\n"] {
            let fx = Fixture::new();
            fx.note(PATH, &task("done", "Ship it", extra));
            settled(fx.once(op, "g-1"));
        }
    }
}

#[test]
fn a_note_in_the_trash_only_lets_its_completion_through() {
    let trashed = |op, status| {
        let fx = Fixture::new();
        fx.note(
            ".maru/trash/tasks/task.md",
            &task(status, "Ship it", "googleTaskId: g-1\n"),
        );
        fx.once(op, "g-1")
    };
    sent(trashed(OutboxOp::Complete, "done"), &["completed"]);
    settled(trashed(OutboxOp::Complete, "active"));
    settled(trashed(OutboxOp::Upsert, "active"));
    settled(trashed(OutboxOp::Reopen, "active"));
    sent(trashed(OutboxOp::Delete, "active"), &["delete", "g-1"]);
}

#[test]
fn a_task_request_without_any_note_is_held() {
    for op in [OutboxOp::Upsert, OutboxOp::Complete, OutboxOp::Reopen] {
        let fx = Fixture::new();
        let queued = fx.queue(op, PATH, "g-1");
        let row = fx.drained(&queued);
        let file = format!("{}.json", queued.id);
        held((row, fx.log()), &["g-1", "googleTaskId", &file]);
    }
}

#[test]
fn the_status_of_the_note_decides_about_completion_and_reopen() {
    let with = |op, status: &str| {
        let fx = Fixture::new();
        fx.note(PATH, &task(status, "Ship it", "googleTaskId: g-1\n"));
        fx.once(op, "g-1")
    };
    sent(with(OutboxOp::Complete, "done"), &["completed"]);
    settled(with(OutboxOp::Complete, "active"));
    sent(with(OutboxOp::Reopen, "active"), &["needsAction"]);
    settled(with(OutboxOp::Reopen, "done"));
    settled(with(OutboxOp::Reopen, "cancelled"));
}

#[test]
fn a_task_delete_is_sent_only_when_no_note_names_the_id() {
    let fx = Fixture::new();
    sent(fx.once(OutboxOp::Delete, "g-1"), &["delete", "g-1"]);

    let fx = Fixture::new();
    fx.note(
        "calendar/kept.md",
        &task("active", "Ship it", "googleTaskId: g-1\n"),
    );
    settled(fx.once(OutboxOp::Delete, "g-1"));
}

#[test]
fn a_note_that_cannot_be_read_holds_the_request_by_its_name() {
    let broken = "---\nstatus: [active\ngoogleTaskId: g-1\n---\n# Ship it\n";
    for op in [
        OutboxOp::Upsert,
        OutboxOp::Complete,
        OutboxOp::Reopen,
        OutboxOp::Delete,
    ] {
        let fx = Fixture::new();
        fx.note("calendar/broken.md", broken);
        held(fx.once(op, "g-1"), &["calendar/broken.md"]);
    }
    // A damaged note that does not contain the ID says nothing about it.
    let fx = Fixture::new();
    fx.note("calendar/broken.md", &broken.replace("g-1", "g-9"));
    sent(fx.once(OutboxOp::Delete, "g-1"), &["delete"]);
}

#[test]
fn notes_that_ask_for_different_things_hold_the_request() {
    let two = |op, first: &str, second: &str| {
        let fx = Fixture::new();
        fx.note(PATH, first);
        fx.note("tasks/active/copy.md", second);
        fx.once(op, "g-1")
    };
    let link = "googleTaskId: g-1\n";
    let names = [PATH, "tasks/active/copy.md"];
    let note = |status, title| task(status, title, link);
    held(
        two(OutboxOp::Upsert, &note("active", "A"), &note("active", "B")),
        &names,
    );
    held(
        two(OutboxOp::Complete, &note("done", "A"), &note("active", "A")),
        &names,
    );
    held(
        two(OutboxOp::Reopen, &note("done", "A"), &note("active", "A")),
        &names,
    );
    sent(
        two(OutboxOp::Upsert, &note("active", "A"), &note("active", "A")),
        &[&format!("File: {PATH}")],
    );
    sent(
        two(OutboxOp::Complete, &note("done", "A"), &note("done", "B")),
        &["completed"],
    );
}

#[test]
fn an_event_update_sends_the_event_the_note_gives_now() {
    let with = |raw: &str| {
        let fx = Fixture::new();
        fx.config();
        fx.note(PATH, raw);
        fx.once(OutboxOp::CalendarUpsert, "g-1")
    };
    let link = "calendarEventId: g-1\n";
    sent(with(&event("Meet v2", link)), &["Meet v2", "c-main"]);
    for extra in [
        "calendarId: c-shared\n",
        "calendarId: c-foreign\n",
        "status: cancelled\n",
    ] {
        settled(with(&event("Meet", &format!("{link}{extra}"))));
    }
    settled(with("---\ncalendarEventId: g-1\n---\n"));
    settled(with(&event("Meet", "")));
}

#[test]
fn an_event_update_without_any_note_is_left_to_the_next_scan() {
    let fx = Fixture::new();
    fx.config();
    settled(fx.once(OutboxOp::CalendarUpsert, "g-1"));
}

#[test]
fn an_ignored_note_gives_no_event_as_in_the_scan() {
    let fx = Fixture::new();
    fx.config();
    fx.note(".maruignore", "tasks/active\n");
    fx.note(PATH, &event("Meet", "calendarEventId: g-1\n"));
    settled(fx.once(OutboxOp::CalendarUpsert, "g-1"));
}

#[test]
fn an_event_delete_is_sent_only_when_no_note_still_gives_the_event() {
    let with = |raw: &str| {
        let fx = Fixture::new();
        fx.config();
        fx.note("calendar/meet.md", raw);
        fx.once(OutboxOp::CalendarDelete, "g-1")
    };
    let link = "calendarEventId: g-1\n";
    settled(with(&event("Meet", link)));
    sent(with(&event("Other", "")), &["delete", "g-1"]);
    sent(
        with(&event("Meet", &format!("{link}status: cancelled\n"))),
        &["delete", "g-1"],
    );
    held(
        with("---\nstatus: [x\ncalendarEventId: g-1\n---\n"),
        &["calendar/meet.md"],
    );
}

#[test]
fn an_unsent_insert_goes_only_to_the_note_it_was_made_for() {
    let with = |raw: &str| {
        let fx = Fixture::new();
        fx.note(PATH, raw);
        fx.once(OutboxOp::Upsert, "")
    };
    sent(
        with(&task("active", "Ship it", "due: 2026-08-01\n")),
        &["insert", "2026-08-01T00:00:00.000Z"],
    );
    held(
        with(&task("active", "Another task", "")),
        &[PATH, "googleTaskInsert"],
    );
}

#[test]
fn an_unsent_insert_whose_note_got_an_id_is_an_update() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship v2", "googleTaskId: g-1\n"));
    let (row, log) = fx.once(OutboxOp::Upsert, "");
    assert_eq!(row.google_task_id, "g-1");
    assert!(!log.contains("insert"), "{log}");
    sent((row, log), &["Ship v2", "g-1"]);
}

#[test]
fn an_unsent_event_insert_with_a_linked_note_is_left_to_the_scan() {
    let fx = Fixture::new();
    fx.config();
    fx.note(PATH, &event("Meet", "calendarEventId: g-1\n"));
    settled(fx.once(OutboxOp::CalendarUpsert, ""));
}

#[test]
fn an_older_insert_follows_the_title_a_newer_request_names() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship v2", ""));
    let older = fx.queue(OutboxOp::Upsert, PATH, "");
    let mut newer = fx.queue(OutboxOp::Upsert, PATH, "");
    newer.payload.as_mut().unwrap().title = "Ship v2".to_string();
    write_record(fx.work(), &newer).unwrap();
    fx.drain(&fx.gws("gws", OK), NOW);
    fx.drain(&fx.gws("gws", OK), LATER);
    assert_eq!(fx.record(&older.id).status, OutboxStatus::Synced);
    assert_eq!(fx.record(&newer.id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("insert"), 1);
    assert!(!fx.log().contains("\"Ship it\""), "{}", fx.log());
}
