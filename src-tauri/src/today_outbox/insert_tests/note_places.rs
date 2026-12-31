//! One table for every folder a search reads and everything that can be wrong with
//! a note there (#790). A place or a state that decides differently fails here.

use super::note_check::{event, held, sent, settled, task, CONFIG, PATH};
use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

const TASK_OPS: [OutboxOp; 4] = [
    OutboxOp::Upsert,
    OutboxOp::Complete,
    OutboxOp::Reopen,
    OutboxOp::Delete,
];
const LINK: &str = "googleTaskId: g-1\ngoogleTaskListId: list-7\n";
const REFUSED: &str = "echo '{\"error\":{\"code\":400,\"message\":\"Invalid Value\"}}'; exit 1\n";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Tasks,
    Calendar,
    LinkedBucket,
    LinkedOutside,
    RecordFolder,
    Trash,
}

const PLACES: [Place; 6] = [
    Place::Tasks,
    Place::Calendar,
    Place::LinkedBucket,
    Place::LinkedOutside,
    Place::RecordFolder,
    Place::Trash,
];

impl Place {
    /// The name of a note in this place. The linked bucket is made on the way.
    fn note(self, fx: &Fixture, outside: &Path) -> &'static str {
        let target = match self {
            Self::LinkedBucket => fx.work().join("elsewhere"),
            Self::LinkedOutside => outside.to_path_buf(),
            Self::Tasks => return "tasks/active/other.md",
            Self::Calendar => return "calendar/other.md",
            Self::RecordFolder => return "memos/other.md",
            Self::Trash => return ".maru/trash/tasks/other.md",
        };
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(fx.work().join("tasks")).unwrap();
        symlink(target, fx.work().join("tasks/backlog")).unwrap();
        "tasks/backlog/other.md"
    }
}

fn status_for(op: OutboxOp) -> &'static str {
    match op {
        OutboxOp::Complete => "done",
        _ => "active",
    }
}

#[test]
fn a_note_that_cannot_be_read_holds_every_task_request_in_every_place() {
    for op in TASK_OPS {
        for place in PLACES {
            for state in ["no permission", "not UTF-8", "damaged", "damaged, other ID"] {
                let label = format!("{op:?} {place:?} {state}");
                let fx = Fixture::new();
                let outside = tempfile::tempdir().unwrap();
                let rel = place.note(&fx, outside.path());
                let good = task(status_for(op), "Ship it", LINK);
                fx.note(rel, &good);
                let path = fx.work().join(rel);
                match state {
                    "no permission" => {
                        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap()
                    }
                    "not UTF-8" => fs::write(&path, [good.as_bytes(), b"\xff\n"].concat()).unwrap(),
                    "damaged" => fs::write(&path, format!("---\nbad: [\n{LINK}---\n")).unwrap(),
                    _ => fs::write(&path, "---\nbad: [\ngoogleTaskId: g-9\n---\n").unwrap(),
                }
                let at = if place == Place::RecordFolder {
                    rel
                } else {
                    PATH
                };
                let record = fx.queue(op, at, "g-1");
                let row = fx.drained(&record);
                let text = row.last_error.clone().unwrap_or_default();
                if state == "damaged, other ID" {
                    assert!(!text.contains("note_unreadable"), "{label}: {text}");
                    continue;
                }
                assert_eq!(fx.log(), "", "{label}");
                assert_eq!(row.status, OutboxStatus::RetryNeeded, "{label}");
                assert!(
                    text.contains(rel) && text.contains("g-1"),
                    "{label}: {text}"
                );
            }
        }
    }
}

#[test]
fn a_note_decides_from_every_live_folder() {
    for place in PLACES {
        if place == Place::Trash {
            continue;
        }
        let label = format!("{place:?}");
        for op in [OutboxOp::Upsert, OutboxOp::Complete, OutboxOp::Reopen] {
            let fx = Fixture::new();
            let outside = tempfile::tempdir().unwrap();
            let rel = place.note(&fx, outside.path());
            fx.note(rel, &task(status_for(op), "New title", LINK));
            let record = fx.queue(op, rel, "g-1");
            let row = fx.drained(&record);
            assert_eq!(row.status, OutboxStatus::Synced, "{label} {op:?}: {row:?}");
            assert_eq!(fx.log().lines().count(), 1, "{label} {op:?}");
        }
        // The live note has the ID, so nothing is deleted.
        let fx = Fixture::new();
        let outside = tempfile::tempdir().unwrap();
        let rel = place.note(&fx, outside.path());
        fx.note(rel, &task("active", "Ship it", LINK));
        let record = fx.queue(OutboxOp::Delete, rel, "g-1");
        let row = fx.drained(&record);
        assert_eq!(row.status, OutboxStatus::Synced, "{label}: {row:?}");
        assert_eq!(fx.log(), "", "{label}");
    }
}

#[test]
fn a_note_outside_the_workspace_does_not_stop_other_requests() {
    let fx = Fixture::new();
    let outside = tempfile::tempdir().unwrap();
    let rel = Place::LinkedOutside.note(&fx, outside.path());
    fx.note(rel, &task("active", "Ship it", ""));
    fx.note(
        PATH,
        &task("done", "Ship that", &LINK.replace("g-1", "g-5")),
    );
    let stuck = fx.queue(OutboxOp::Upsert, rel, "");
    let other = fx.queue(OutboxOp::Complete, PATH, "g-5");
    let row = fx.drained(&other);
    assert_eq!(row.status, OutboxStatus::Synced, "{row:?}");
    // The lock covers the folder behind the link, so the new ID is written there.
    let row = fx.record(&stuck.id);
    assert_eq!(row.status, OutboxStatus::Synced, "{row:?}");
    let text = fs::read_to_string(outside.path().join("other.md")).unwrap();
    assert!(text.contains("googleTaskId: g-1"), "{text}");
    assert_eq!(fx.calls("tasks insert"), 1, "{}", fx.log());
}

#[test]
fn the_lock_covers_a_note_behind_a_link_under_any_tasks_root() {
    for root in ["tasks", "work/todo"] {
        let place = |note: &str| {
            let fx = Fixture::new();
            let outside = tempfile::tempdir().unwrap();
            let config = format!("task_management:\n  root: {root}\n");
            fx.note("workspace.config.yaml", &config);
            fs::create_dir_all(fx.work().join(root)).unwrap();
            symlink(outside.path(), fx.work().join(root).join("backlog")).unwrap();
            let rel = format!("{root}/backlog/other.md");
            fx.note(&rel, note);
            (fx, outside, rel)
        };
        let gone = REFUSED
            .replace("400", "404")
            .replace("Invalid Value", "Not Found");
        // The list is gone, so the insert ends and its line is removed again.
        let (fx, _outside, rel) = place(&task("active", "Ship it", ""));
        let record = fx.queue(OutboxOp::Upsert, &rel, "");
        let seen = format!(
            "cd '{}' && grep -q {} {rel} && {gone}",
            fx.work().display(),
            record.id
        );
        fx.drain(&fx.gws("gws", &seen), NOW);
        assert_eq!(fx.calls("insert"), 1, "{root}");
        assert!(read_record(fx.work(), &record.id).is_err(), "{root}");
        assert!(!fx.read(&rel).contains(&record.id), "{}", fx.read(&rel));

        // The item is gone, and the note is no longer where the request says.
        let (fx, _outside, rel) = place(&task("active", "Ship it", LINK));
        let record = fx.queue(OutboxOp::Upsert, &format!("{root}/active/old.md"), "g-1");
        fx.drain(&fx.gws("gws", &gone), NOW);
        let row = fx.record(&record.id);
        let reason = row.last_error.unwrap();
        assert!(reason.starts_with("item_not_found: "), "{root}: {reason}");
        assert!(reason.contains(&rel), "{root}: {reason}");
        assert!(fx.read(&rel).contains("g-1"), "{root}: {}", fx.read(&rel));
    }
}

#[test]
fn a_file_with_two_names_counts_once() {
    let fx = Fixture::new();
    let outside = tempfile::tempdir().unwrap();
    let rel = Place::LinkedBucket.note(&fx, outside.path());
    fx.note(rel, &task("active", "New title", LINK));
    // This request makes the target of the link a folder of its own.
    fx.queue(OutboxOp::Complete, "elsewhere/gone.md", "g-7");
    let record = fx.queue(OutboxOp::Upsert, rel, "g-1");
    let row = fx.drained(&record);
    assert_eq!(row.status, OutboxStatus::Synced, "{row:?}");
    assert!(fx.log().contains(&format!("File: {rel}")), "{}", fx.log());
}

#[test]
fn every_task_request_goes_to_the_list_that_its_note_names() {
    for op in TASK_OPS {
        let fx = Fixture::new();
        let rel = if op == OutboxOp::Delete {
            ".maru/trash/tasks/other.md"
        } else {
            PATH
        };
        let moved = LINK.replace("list-7", "list-8");
        fx.note(rel, &task(status_for(op), "Ship it", &moved));
        let record = fx.queue(op, PATH, "g-1");
        sent((fx.drained(&record), fx.log()), &["list-8"]);
    }
}

#[test]
fn a_note_that_names_another_item_by_now_keeps_its_link() {
    let cases = [
        (OutboxOp::Upsert, "googleTaskId", LINK),
        (
            OutboxOp::CalendarUpsert,
            "calendarEventId",
            "calendarEventId: g-1\ncalendarId: c-main\n",
        ),
        (
            OutboxOp::CalendarDelete,
            "calendarEventId",
            "status: cancelled\ncalendarEventId: g-1\ncalendarId: c-main\n",
        ),
    ];
    for (op, key, link) in cases {
        let fx = Fixture::new();
        fx.config();
        let raw = if op.is_calendar() {
            event("Meet", link)
        } else {
            task("active", "Ship it", link)
        };
        fx.note(PATH, &raw);
        let record = fx.queue(op, PATH, "g-1");
        let gone = REFUSED
            .replace("400", "404")
            .replace("Invalid Value", "Not Found");
        // While Google answers, the person gives the note another item.
        let note = fx.work().join(PATH);
        let note = note.display();
        let body =
            format!("sed 's/g-1/g-2/' '{note}' > '{note}.new' && mv '{note}.new' '{note}'\n{gone}");
        fx.drain(&fx.gws("gws", &body), NOW);
        let text = fs::read_to_string(fx.work().join(PATH)).unwrap();
        assert!(text.contains(&format!("{key}: g-2")), "{op:?}: {text}");
        assert!(!text.contains(&record.id), "{op:?}: {text}");
    }
}

#[test]
fn a_link_is_removed_only_from_text_that_names_the_item_of_the_call() {
    let fx = Fixture::new();
    fx.config();
    let call = fx.queue(OutboxOp::Upsert, PATH, "g-1");
    let is_link = |call: &OutboxRecord, raw: &str| {
        send_gate::link_to_item(fx.work(), call, raw)
            .unwrap()
            .is_some()
    };
    let raw = task("active", "Ship it", LINK);
    assert!(is_link(&call, &raw));
    // The same list with another item, and the same item in another list.
    assert!(!is_link(&call, &raw.replace("g-1", "g-2")));
    assert!(!is_link(&call, &raw.replace("list-7", "list-8")));
    let call = fx.queue(OutboxOp::CalendarUpsert, PATH, "g-1");
    let raw = event("Meet", "calendarEventId: g-1\ncalendarId: main\n");
    assert!(is_link(&call, &raw));
    assert!(!is_link(&call, &raw.replace("g-1", "g-2")));
}

#[test]
fn a_refusal_stays_in_front_of_the_newest_reason_while_its_line_may_be_there() {
    let broken = "tasks/active/broken.md";
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let gone = REFUSED
        .replace("400", "404")
        .replace("Invalid Value", "Not Found");
    let body = format!(
        "cd '{}' && sed 's/^status.*/bad: [/' {PATH} > {broken}\n{gone}",
        fx.work().display(),
    );
    fx.drain(&fx.gws("gws", &body), NOW);
    // Held again before a call, twice.
    for _ in 0..2 {
        let mut row = fx.record(&record.id);
        row.next_retry_at = None;
        write_record(fx.work(), &row).unwrap();
        let row = fx.drained(&record);
        let text = row.last_error.unwrap();
        assert_eq!(fx.log(), "");
        for needle in ["Not Found", "cannot remove the line", broken] {
            assert!(text.contains(needle), "{needle}: {text}");
        }
        assert_eq!(text.matches("Not Found").count(), 1, "{text}");
        assert!(!send_gate::answer_in(&text).contains(broken), "{text}");
    }
}

#[test]
fn notes_with_different_lists_do_not_hide_which_one_has_the_item() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = super::write_back::unknown(&fx, OutboxOp::Upsert);
    let other = "tasks/done/task-2.md";
    let named = |id: &str, list: &str| {
        let line = format!("googleTaskInsert: {}", record.id);
        format!("{line}\ngoogleTaskId: {id}\ngoogleTaskListId: {list}\n")
    };
    fx.note(PATH, &task("active", "Ship it", &named("g-9", "list-a")));
    fx.note(
        other,
        &task("active", "Ship it too", &named("g-8", "list-b")),
    );
    let row = fx.drained(&record);
    let text = row.last_error.unwrap_or_default();
    let line = format!("googleTaskInsert: {}", record.id);
    for needle in [PATH, other, &format!("have the line \"{line}\"")] {
        assert!(text.contains(needle), "{needle}: {text}");
    }
    for rel in [PATH, other] {
        assert!(fx.read(rel).contains(&record.id), "{}", fx.read(rel));
    }
}

#[test]
fn without_gws_a_damaged_outbox_file_is_the_reason_of_an_insert() {
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    fs::write(record_path(fx.work(), "damaged"), "{").unwrap();
    let missing = fx.work().join("no-gws").display().to_string();
    let _ = task_integrations_drain(fx.work_path(), NOW.to_string(), Some(missing));
    let row = fx.record(&record.id);
    let text = row.last_error.clone().unwrap_or_default();
    assert!(text.contains("damaged"), "{row:?}");
}

#[test]
fn a_kept_and_a_cancelled_event_hold_the_update_and_name_both_notes() {
    let link = "calendarEventId: g-1\ncalendarId: c-main\n";
    let cancelled = format!("status: cancelled\n{link}");
    let run = |op, kept: &str, dropped: &str| {
        let fx = Fixture::new();
        fx.config();
        fx.note(kept, &event("Meet", link));
        fx.note(dropped, &event("Meet", &cancelled));
        let record = fx.queue(op, kept, "g-1");
        (fx.drained(&record), fx.log())
    };
    let (copy, calendar) = ("tasks/active/copy.md", "calendar/meet.md");
    held(run(OutboxOp::CalendarUpsert, PATH, copy), &[PATH, copy]);
    held(
        run(OutboxOp::CalendarUpsert, calendar, copy),
        &[calendar, copy],
    );
    held(
        run(OutboxOp::CalendarUpsert, calendar, "calendar/copy.md"),
        &[calendar, "calendar/copy.md"],
    );
    // A note in `tasks` and its copy in `calendar` are two notes as well.
    held(
        run(OutboxOp::CalendarUpsert, PATH, calendar),
        &[PATH, calendar],
    );
    held(run(OutboxOp::CalendarDelete, PATH, copy), &[PATH, copy]);
}

#[test]
fn a_note_in_a_linked_bucket_gives_no_event() {
    let fx = Fixture::new();
    let outside = tempfile::tempdir().unwrap();
    fx.config();
    let rel = Place::LinkedBucket.note(&fx, outside.path());
    fx.note(
        rel,
        &event("Meet v2", "calendarEventId: g-1\ncalendarId: c-main\n"),
    );
    let record = fx.queue(OutboxOp::CalendarUpsert, rel, "g-1");
    settled((fx.drained(&record), fx.log()));
}

#[test]
fn a_calendar_that_is_also_read_only_is_no_destination() {
    let fx = Fixture::new();
    fx.note(
        "workspace.config.yaml",
        &CONFIG.replace("id: c-main", "id: c-shared"),
    );
    fx.note(
        PATH,
        &event("Meet v2", "calendarEventId: g-1\ncalendarId: main\n"),
    );
    let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "g-1");
    let row = fx.drained(&record);
    assert_eq!(fx.log(), "", "{row:?}");
}
