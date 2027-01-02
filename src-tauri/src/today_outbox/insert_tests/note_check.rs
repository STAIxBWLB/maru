//! A queued request is checked against the notes right before it is sent (#790).
//! Each test covers rows of the tables in the issue.

use super::*;

pub(super) const PATH: &str = "tasks/active/task.md";
pub(super) const OK: &str = "echo '{\"id\":\"g-1\"}'\n";
pub(super) const CONFIG: &str = "task_management:\n  timezone: Asia/Seoul\n  google:\n    calendar:\n      default_calendar: main\n      calendars:\n        main: { id: c-main, label: Main }\n      read_only:\n        shared: { id: c-shared, label: Shared }\n";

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
fn two_notes_with_the_id_hold_the_request() {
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
    // Also when they ask for the same thing.
    held(
        two(OutboxOp::Upsert, &note("active", "A"), &note("active", "A")),
        &names,
    );
    held(
        two(OutboxOp::Complete, &note("done", "A"), &note("done", "B")),
        &names,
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
    let once = |link: &str| {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship v2", link));
        fx.once(OutboxOp::Upsert, "")
    };
    let (row, log) = once("googleTaskId: g-1\ngoogleTaskListId: list-1\n");
    assert_eq!(row.google_task_id, "g-1");
    assert!(!log.contains("insert"), "{log}");
    sent((row, log), &["Ship v2", "g-1", "list-1"]);
    // The ID alone does not say that the list of the request has the task.
    held(
        once("googleTaskId: g-1\n"),
        &["container_unknown", PATH, "googleTaskListId", "list-7"],
    );
}

#[test]
fn an_unsent_event_insert_with_a_linked_note_is_left_to_the_scan() {
    let fx = Fixture::new();
    fx.config();
    fx.note(PATH, &event("Meet", "calendarEventId: g-1\n"));
    settled(fx.once(OutboxOp::CalendarUpsert, ""));
}

#[test]
fn an_older_insert_waits_until_the_newer_request_gave_the_note_its_id() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship v2", ""));
    let older = fx.queue(OutboxOp::Upsert, PATH, "");
    let mut newer = fx.queue(OutboxOp::Upsert, PATH, "");
    newer.payload.as_mut().unwrap().title = "Ship v2".to_string();
    write_record(fx.work(), &newer).unwrap();
    let reason = fx.held_alone(&fx.gws("gws", OK), NOW, &older);
    assert!(reason.contains("another title"), "{reason}");
    fx.drain_ids(&fx.gws("gws", OK), NOW, &[&newer.id]).unwrap();
    fx.drain(&fx.gws("gws", OK), LATER);
    assert_eq!(fx.record(&older.id).status, OutboxStatus::Synced);
    assert_eq!(fx.record(&newer.id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("insert"), 1);
    assert!(!fx.log().contains("\"Ship it\""), "{}", fx.log());
}

/// The note may be a new one at the path of a deleted one, whichever was queued first.
#[test]
fn a_request_with_the_title_of_the_note_says_nothing_about_another_one() {
    for (first, second) in [(NOW, LATER), (LATER, NOW), (NOW, NOW)] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship v2", ""));
        let older = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.created_at = first.to_string();
        });
        let newer = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.created_at = second.to_string();
            record.payload.as_mut().unwrap().title = "Ship v2".to_string();
        });
        let records = [older.clone(), newer];
        match InsertGuard::new(fx.work(), &records).decide(&older) {
            send_gate::Decision::Hold(reason) => {
                assert!(reason.contains("another title"), "{reason}");
            }
            _ => panic!("{first} {second}"),
        }
    }
}

#[test]
fn a_web_request_without_its_receipt_does_not_show_a_new_title() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship v2", ""));
    let older = fx.queue(OutboxOp::Upsert, PATH, "");
    let mut newer = fx.queue(OutboxOp::Upsert, PATH, "");
    newer.payload.as_mut().unwrap().title = "Ship v2".to_string();
    newer.web_action_id = Some("7b0c3f0e-5d3a-4c55-9a43-0d6d4a1f2b11".to_string());
    write_record(fx.work(), &newer).unwrap();
    let receipt = newer.web_action_id.as_deref().unwrap();
    let parts = [PATH, "another title", receipt, "apply it again"];
    held((fx.drained(&older), fx.log()), &parts);

    // A list of receipts that cannot be read says nothing about this one.
    let ledger = crate::today_store::today_dir(fx.work()).join("web-actions/applied.jsonl");
    fs::create_dir_all(ledger.parent().unwrap()).unwrap();
    fs::write(&ledger, "{\n").unwrap();
    let older = fx.stored(fx.record(&older.id), |record| record.next_retry_at = None);
    let parts = [receipt, "cannot check its receipt", "applied.jsonl line 1"];
    let row = fx.drained(&older);
    let reason = row.last_error.clone().unwrap();
    assert!(!reason.contains("apply it again"), "{reason}");
    held((row, fx.log()), &parts);
}

#[test]
fn a_note_whose_header_maru_would_double_is_held_and_keeps_its_text() {
    let raw = task("active", "Ship it", "").replace('\n', "\r\n");
    held_untouched(&raw, "CRLF");
}

#[test]
fn a_note_with_a_byte_order_mark_is_held_and_keeps_its_text() {
    let raw = format!("\u{feff}{}", task("active", "Ship it", ""));
    held_untouched(&raw, "byte order mark");
}

#[test]
fn a_name_that_starts_like_the_end_of_the_header_hides_no_google_id() {
    for first in ["\n", "# mine\n"] {
        let link = "googleTaskId: g-1\ngoogleTaskListId: list-1\n";
        let raw = task("active", "Ship it", link).replacen(
            "---\n",
            &format!("---\n{first}---custom: keep\n"),
            1,
        );
        let fx = Fixture::new();
        fx.note(PATH, &raw);
        let queued = fx.queue(OutboxOp::Upsert, PATH, "");
        let (row, log) = (fx.drained(&queued), fx.log());
        assert!(!log.contains("insert"), "{log}");
        sent((row, log), &["Ship it", "g-1", "list-1"]);
        assert!(fx.read(PATH).contains("---custom: keep\n"));
    }
}

#[test]
fn a_note_whose_header_has_no_end_is_held_and_keeps_its_text() {
    let raw = task("active", "Ship it", "googleTaskId: g-1\n");
    let at = raw.rfind("---\n").unwrap();
    held_untouched(
        &format!("{}--- end\n{}", &raw[..at], &raw[at + 4..]),
        "no line ends",
    );
}

#[test]
fn a_note_whose_first_line_opens_no_header_is_held_with_advice_for_that_line() {
    let raw = format!("-{}", task("active", "Ship it", ""));
    held_untouched(&raw, "opens no header");
}

fn held_untouched(raw: &str, cause: &str) {
    let fx = Fixture::new();
    fx.note(PATH, raw);
    held(fx.once(OutboxOp::Upsert, ""), &[PATH, cause, "save it"]);
    assert_eq!(fs::read_to_string(fx.work().join(PATH)).unwrap(), raw);
}

#[test]
fn a_readable_copy_does_not_hide_a_damaged_note_with_the_same_line() {
    let broken = "tasks/active/broken.md";
    let fx = Fixture::new();
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let line = format!("googleTaskInsert: {}\n", record.id);
    fx.note(PATH, &task("active", "Ship it", &line));
    fx.note(broken, &format!("---\n{line}bad: [\n---\n# Ship it\n"));
    held((fx.drained(&record), fx.log()), &[broken, &record.id]);
}

#[test]
fn a_readable_copy_does_not_hide_a_damaged_note_with_the_same_id() {
    let broken = "tasks/active/broken.md";
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", "googleTaskId: g-1\n"));
    fx.note(broken, "---\ngoogleTaskId: g-1\nbad: [\n---\n# Other\n");
    held(fx.once(OutboxOp::Upsert, "g-1"), &[broken, "g-1"]);
}

#[test]
fn nothing_is_created_while_an_outbox_file_cannot_be_read() {
    let fx = Fixture::new();
    fx.note(
        PATH,
        &task("active", "Ship it", "googleTaskListId: list-7\n"),
    );
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let damaged = record_path(fx.work(), "damaged");
    fs::write(&damaged, "{").unwrap();
    held((fx.drained(&record), fx.log()), &["damaged"]);
    fs::remove_file(damaged).unwrap();
    let mut record = fx.record(&record.id);
    record.next_retry_at = None;
    write_record(fx.work(), &record).unwrap();
    sent((fx.drained(&record), fx.log()), &["tasks insert"]);
}

#[test]
fn an_event_in_a_calendar_that_is_read_only_now_is_not_deleted() {
    let fx = Fixture::new();
    let link = "status: cancelled\ncalendarEventId: g-1\ncalendarId: c-shared\n";
    fx.note(PATH, &event("Meet", link));
    read_only_delete_is_held(&fx);
}

#[test]
fn an_event_without_a_note_in_a_read_only_calendar_is_not_deleted() {
    read_only_delete_is_held(&Fixture::new());
}

fn read_only_delete_is_held(fx: &Fixture) {
    fx.config();
    let mut record = fx.queue(OutboxOp::CalendarDelete, PATH, "g-1");
    record.calendar_id = Some("c-shared".to_string());
    write_record(fx.work(), &record).unwrap();
    held(
        (fx.drained(&record), fx.log()),
        &["c-shared", "read_only", "g-1", "workspace.config.yaml"],
    );
}

#[test]
fn a_completion_goes_to_the_list_of_the_insert_whose_line_the_note_has() {
    goes_to_the_list_of_the_insert(OutboxOp::Complete, "done");
}

#[test]
fn a_reopen_goes_to_the_list_of_the_insert_whose_line_the_note_has() {
    goes_to_the_list_of_the_insert(OutboxOp::Reopen, "active");
}

fn goes_to_the_list_of_the_insert(op: OutboxOp, status: &str) {
    let fx = Fixture::new();
    // Google may have made the item, so its line says where that item is.
    let insert = fx.stored(
        fx.queue(OutboxOp::Upsert, "tasks/active/first.md", ""),
        |record| {
            record.status = OutboxStatus::AuthBlocked;
            record.last_error = Some(PROVIDER_OUTCOME_UNKNOWN.to_string());
        },
    );
    let mut request = fx.queue(op, PATH, "g-1");
    request.google_task_list_id = None;
    write_record(fx.work(), &request).unwrap();
    // The person wrote the ID, and the line of the insert is still there.
    let link = format!("googleTaskId: g-1\ngoogleTaskInsert: {}\n", insert.id);
    fx.note(PATH, &task(status, "Ship it", &link));
    let ids = [request.id.clone()];
    let run = || {
        let gws = Some(fx.gws("gws", OK));
        drain_counting(fx.work_path(), NOW.to_string(), gws, Some(&ids[..]), |_| {
            true
        })
        .unwrap()
    };
    let file = record_path(fx.work(), &insert.id);
    let stored = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    // A chosen request that is held is reported, not saved.
    let reason = run().unfinished[0].reason.clone();
    for needle in [PATH, &insert.id, "googleTaskListId"] {
        assert!(reason.contains(needle), "{reason}");
    }
    assert_eq!(fx.log(), "");
    fs::write(&file, stored).unwrap();
    run();
    sent((fx.record(&request.id), fx.log()), &["list-7", "g-1"]);
}

#[test]
fn notes_that_name_different_lists_hold_a_completion() {
    let fx = Fixture::new();
    let copy = "tasks/active/copy.md";
    let link = |list: &str| format!("googleTaskId: g-1\ngoogleTaskListId: {list}\n");
    fx.note(PATH, &task("done", "Ship it", &link("list-1")));
    fx.note(copy, &task("done", "Ship it", &link("list-2")));
    held(fx.once(OutboxOp::Complete, "g-1"), &[PATH, copy]);
}

/// Whether a linked note without a status counts as done at `rel`.
fn counts_as_done(config: Option<&str>, rel: &str) -> bool {
    let [complete, reopen] = [OutboxOp::Complete, OutboxOp::Reopen].map(|op| {
        let fx = Fixture::new();
        if let Some(config) = config {
            fx.note("workspace.config.yaml", config);
        }
        fx.note(rel, "---\ngoogleTaskId: g-1\n---\n# Ship it\n");
        let record = fx.queue(op, rel, "g-1");
        assert_eq!(fx.drained(&record).status, OutboxStatus::Synced);
        !fx.log().is_empty()
    });
    assert_ne!(complete, reopen);
    complete
}

#[test]
fn a_note_without_a_status_has_the_status_of_its_folder() {
    assert!(counts_as_done(None, "tasks/archive/task.md"));
    assert!(!counts_as_done(None, PATH));
}

#[test]
fn the_folder_of_a_note_counts_from_the_configured_tasks_root() {
    let config = Some("task_management:\n  root: work/todo\n");
    assert!(counts_as_done(config, "work/todo/archive/task.md"));
    assert!(!counts_as_done(config, "work/todo/active/archive/task.md"));
}

#[test]
fn a_folder_outside_the_tasks_root_gives_no_status() {
    assert!(!counts_as_done(None, "calendar/archive/task.md"));
}

#[test]
fn a_trashed_note_without_a_status_has_the_status_of_the_folder_it_left() {
    let raw = "---\ngoogleTaskId: g-1\n---\n# Ship it\n";
    let trashed = |rel| {
        let fx = Fixture::new();
        fx.note(".maru/trash/tasks/task.md", raw);
        let record = fx.queue(OutboxOp::Complete, rel, "g-1");
        (fx.drained(&record), fx.log())
    };
    sent(trashed("tasks/archive/task.md"), &["completed", "g-1"]);
    settled(trashed(PATH));
}

#[test]
fn a_completion_goes_out_only_for_the_text_of_the_deleted_note_it_was_judged_by() {
    let trash = ".maru/trash/tasks/task.md";
    let fx = Fixture::new();
    fx.note(trash, &task("done", "Ship it", "googleTaskId: g-1\n"));
    let record = fx.queue(OutboxOp::Complete, PATH, "g-1");
    let (rel, judged) = send_gate::note_to_send(fx.work(), &record).unwrap();
    assert_eq!((rel.as_str(), &judged), (trash, &fx.read(trash)));
    let mut call = record;
    call.task_path = rel;
    assert_eq!(send_gate::note_changed(fx.work(), &call, &judged), None);
    fx.note(trash, &task("active", "Ship it", "googleTaskId: g-1\n"));
    let changed = send_gate::note_changed(fx.work(), &call, &judged).unwrap();
    assert!(changed.contains(trash), "{changed}");
}

#[test]
fn renamed_notes_are_read_once() {
    let fx = Fixture::new();
    let mut records = Vec::new();
    for number in 0..5 {
        let rel = format!("tasks/active/n-{number}.md");
        fx.note(&rel, &task("active", "New", ""));
        records.push(fx.queue(OutboxOp::Upsert, &rel, ""));
        let mut newer = fx.queue(OutboxOp::Upsert, &rel, "");
        newer.payload.as_mut().unwrap().title = "New".to_string();
        records.push(newer);
    }
    let guard = InsertGuard::new(fx.work(), &records);
    let count = || send_gate::NOTE_READS.with(std::cell::Cell::get);
    let before = count();
    for record in &records {
        guard.decide(record);
    }
    // The headers and the titles come from one reading.
    assert_eq!(count() - before, 1);
}

#[cfg(unix)]
#[test]
fn a_note_that_names_the_item_does_not_stand_in_for_an_unreadable_one() {
    use std::os::unix::fs::PermissionsExt;
    let other = "calendar/other.md";
    for op in [OutboxOp::Complete, OutboxOp::CalendarUpsert] {
        let fx = Fixture::new();
        fx.config();
        let raw = if op.is_calendar() {
            event("Meet v2", "calendarEventId: g-1\n")
        } else {
            task("done", "Ship it", "googleTaskId: g-1\n")
        };
        fx.note(PATH, &raw);
        fx.note(other, &raw);
        let path = fx.work().join(other);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        held(fx.once(op, "g-1"), &[other, "g-1", "nothing was sent"]);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[test]
fn a_damaged_note_in_the_trash_holds_the_request_by_its_name() {
    let trash = ".maru/trash/tasks/task.md";
    for op in [OutboxOp::Upsert, OutboxOp::Complete, OutboxOp::Reopen] {
        let fx = Fixture::new();
        fx.note(trash, "---\ngoogleTaskId: g-1\nbad: [\n---\n");
        held(fx.once(op, "g-1"), &[trash, "g-1"]);
    }
}

/// The last of the two lines counts for a parse, so an empty one hides the link.
#[test]
fn a_google_property_that_is_there_twice_holds_the_request() {
    let cases = [
        (OutboxOp::Upsert, "", "googleTaskId: g-1\ngoogleTaskId:\n"),
        (
            OutboxOp::Upsert,
            "g-1",
            "googleTaskId:\ngoogleTaskId: g-1\n",
        ),
        (
            OutboxOp::Complete,
            "g-1",
            "googleTaskId: g-1\ngoogleTaskListId: a\ngoogleTaskListId: b\n",
        ),
        (
            OutboxOp::CalendarUpsert,
            "",
            "calendar_event_id: g-1\ncalendar_event_id:\n",
        ),
        (
            OutboxOp::CalendarDelete,
            "g-1",
            "calendarEventId: g-1\ncalendarEventId:\n",
        ),
    ];
    for (op, id, extra) in cases {
        let fx = Fixture::new();
        fx.config();
        let raw = if op.is_calendar() {
            event("Meet v2", extra)
        } else {
            task("done", "Ship it", extra)
        };
        fx.note(PATH, &raw);
        held(fx.once(op, id), &[PATH, "twice", "nothing was sent"]);
        assert_eq!(fs::read_to_string(fx.work().join(PATH)).unwrap(), raw);
    }
}

#[test]
fn a_header_that_cannot_take_the_line_holds_the_insert_and_keeps_its_text() {
    let raw = "---\n{status: active}\n---\n# Ship it\n";
    let fx = Fixture::new();
    fx.note(PATH, raw);
    held(
        fx.once(OutboxOp::Upsert, ""),
        &[PATH, "googleTaskInsert", "on each line"],
    );
    assert_eq!(fs::read_to_string(fx.work().join(PATH)).unwrap(), raw);
}

/// The stored list is the default one; the insert went to another list.
fn linked_by_an_insert_elsewhere(op: OutboxOp, status: &str, rel: &str) -> (OutboxRecord, String) {
    let fx = Fixture::new();
    let mut insert = fx.queue(OutboxOp::Upsert, "tasks/active/first.md", "");
    insert.google_task_list_id = Some("list-insert".to_string());
    insert.status = OutboxStatus::AuthBlocked;
    insert.last_error = Some(PROVIDER_OUTCOME_UNKNOWN.to_string());
    write_record(fx.work(), &insert).unwrap();
    let link = format!("googleTaskId: g-1\ngoogleTaskInsert: {}\n", insert.id);
    fx.note(rel, &task(status, "Ship v2", &link));
    fx.once(op, "g-1")
}

#[test]
fn a_task_request_goes_to_the_list_of_the_insert_before_its_stored_one() {
    let trash = ".maru/trash/tasks/task.md";
    for (op, status, rel) in [
        (OutboxOp::Upsert, "active", PATH),
        (OutboxOp::Complete, "done", PATH),
        (OutboxOp::Reopen, "active", PATH),
        (OutboxOp::Complete, "done", trash),
    ] {
        sent(
            linked_by_an_insert_elsewhere(op, status, rel),
            &["list-insert", "g-1"],
        );
    }
}

#[test]
fn a_deleted_event_leaves_the_link_of_a_note_in_another_calendar() {
    let fx = Fixture::new();
    fx.config();
    let link = "status: cancelled\ncalendarEventId: g-1\n";
    let other = "calendar/other.md";
    let other_raw = event("Meet", &format!("{link}calendarId: c-foreign\n"));
    fx.note(PATH, &event("Meet", &format!("{link}calendarId: main\n")));
    // Two notes with the ID hold the delete, so the other one appears meanwhile.
    fx.note("other.txt", &other_raw);
    let record = fx.queue(OutboxOp::CalendarDelete, PATH, "g-1");
    let body = format!(
        "cd '{}' && mkdir -p calendar && cp other.txt {other}\n{OK}",
        fx.work().display()
    );
    fx.drain(&fx.gws("gws", &body), NOW);
    assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
    let read = |rel| fs::read_to_string(fx.work().join(rel)).unwrap();
    assert!(!read(PATH).contains("calendarEventId"));
    assert_eq!(read(other), other_raw);
}

#[test]
fn a_new_request_reads_no_note() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", "googleTaskId: g-1\n"));
    fx.queue(OutboxOp::Upsert, PATH, "g-1");
    let count = || send_gate::NOTE_READS.with(std::cell::Cell::get);
    let before = count();
    fx.queue(OutboxOp::Upsert, PATH, "g-1");
    fx.queue(OutboxOp::CalendarUpsert, PATH, "g-2");
    assert_eq!(count(), before);
}

#[test]
fn a_chosen_request_that_no_sync_repeats_names_the_retry() {
    for (op, status, next) in [
        (OutboxOp::Complete, OutboxStatus::AuthBlocked, "next Retry"),
        (OutboxOp::Complete, OutboxStatus::RetryNeeded, "next Retry"),
        (
            OutboxOp::CalendarUpsert,
            OutboxStatus::AuthBlocked,
            "next Retry",
        ),
        (
            OutboxOp::CalendarUpsert,
            OutboxStatus::RetryNeeded,
            "next sync",
        ),
    ] {
        let fx = Fixture::new();
        let mut request = fx.queue(op, PATH, "g-1");
        request.status = status;
        write_record(fx.work(), &request).unwrap();
        fx.note(
            PATH,
            "---\ngoogleTaskId: g-1\ncalendarEventId: g-1\nbad: [\n---\n",
        );
        let gws = Some(fx.gws("gws", OK));
        let ids = [request.id.clone()];
        let run = drain_counting(fx.work_path(), NOW.to_string(), gws, Some(&ids[..]), |_| {
            true
        });
        let reason = run.unwrap().unfinished[0].reason.clone();
        assert!(reason.contains(next), "{op:?} {status:?}: {reason}");
    }
}

#[test]
fn a_chosen_insert_with_an_unknown_result_names_the_control_it_has() {
    // The path is not advice, so its words stay.
    let path = "tasks/active/next sync.md";
    let fx = Fixture::new();
    let mut request = fx.queue(OutboxOp::Upsert, path, "");
    request.status = OutboxStatus::AuthBlocked;
    request.last_error = Some(PROVIDER_OUTCOME_UNKNOWN.to_string());
    write_record(fx.work(), &request).unwrap();
    let line = format!("googleTaskInsert: {}\n", request.id);
    fx.note(path, &task("active", "Ship it", &line));
    fx.note(PATH, &task("active", "Ship it", &line));
    let gws = Some(fx.gws("gws", OK));
    let ids = [request.id.clone()];
    let run = drain_counting(fx.work_path(), NOW.to_string(), gws, Some(&ids[..]), |_| {
        true
    });
    let reason = run.unwrap().unfinished[0].reason.clone();
    assert!(reason.contains("the next Refresh all "), "{reason}");
    assert!(reason.contains(path), "{reason}");
    assert!(!reason.contains("the next sync "), "{reason}");
}

#[test]
fn only_a_request_that_a_sync_takes_is_left_to_a_later_sync() {
    for (op, status, later) in [
        (OutboxOp::Complete, OutboxStatus::Ready, false),
        (OutboxOp::CalendarDelete, OutboxStatus::Ready, true),
        (OutboxOp::CalendarDelete, OutboxStatus::AuthBlocked, false),
    ] {
        let fx = Fixture::new();
        fx.config();
        let ids = "googleTaskId: g-1\ncalendarEventId: g-1\n";
        fx.note(
            PATH,
            &if op.is_calendar() {
                event("Meet", &format!("status: cancelled\n{ids}"))
            } else {
                task("done", "Ship it", ids)
            },
        );
        let mut request = fx.queue(op, PATH, "g-1");
        request.status = status;
        write_record(fx.work(), &request).unwrap();
        let other = fx.other_process();
        other.try_lock().unwrap();
        let gws = Some(fx.gws("gws", OK));
        let ids = [request.id.clone()];
        let run = drain_counting(fx.work_path(), NOW.to_string(), gws, Some(&ids[..]), |_| {
            true
        });
        let reason = run.unwrap().unfinished[0].reason.clone();
        assert!(reason.contains("choose Retry in Today"), "{reason}");
        assert_eq!(reason.contains("later sync"), later, "{reason}");
    }
}

#[test]
fn a_newer_request_of_another_note_does_not_show_a_new_title() {
    let other = "tasks/active/other.md";
    for id in ["", "g-5"] {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship v2", ""));
        let older = fx.queue(OutboxOp::Upsert, PATH, "");
        let mut newer = fx.queue(OutboxOp::Upsert, PATH, id);
        newer.payload.as_mut().unwrap().title = "Ship v2".to_string();
        write_record(fx.work(), &newer).unwrap();
        // The newer request is about a note that has moved since.
        let extra = if id.is_empty() {
            format!("googleTaskInsert: {}\n", newer.id)
        } else {
            format!("googleTaskId: {id}\ngoogleTaskListId: list-7\n")
        };
        fx.note(other, &task("active", "Ship v2", &extra));
        let row = fx.drained(&older);
        assert_ne!(row.status, OutboxStatus::Synced, "{id}: {}", fx.log());
        let reason = row.last_error.unwrap();
        assert!(reason.contains("another title"), "{reason}");
        assert_eq!(fx.calls("insert"), usize::from(id.is_empty()));
        assert!(!fx.read(PATH).contains("googleTask"), "{}", fx.read(PATH));
    }
}
