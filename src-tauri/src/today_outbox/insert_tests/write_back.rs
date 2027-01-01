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
fn an_update_without_an_item_at_google_waits_and_makes_no_new_one() {
    for (op, id, container, named) in LINKS {
        for code in ["404", "410"] {
            for listed in [true, false] {
                let case = format!("{op:?} {code} {listed}");
                let list = format!("{container}: {named}\n");
                let (fx, record, raw) = linked(op, if listed { &list } else { "" });
                let gone = GONE.replace("404", code);
                for (now, attempts) in [(NOW, 1), (LATER, 2), (NEXT_DAY, 3)] {
                    assert_eq!(fx.drain(&fx.gws("gws", &gone), now).failed, 1, "{case}");
                    let row = fx.record(&record.id);
                    assert_eq!(row.status, OutboxStatus::RetryNeeded, "{case}");
                    assert_eq!(
                        (row.attempts, row.google_task_id.as_str()),
                        (attempts, "g-1")
                    );
                    let reason = row.last_error.unwrap();
                    assert!(reason.starts_with("item_not_found: "), "{case}: {reason}");
                    for needle in ["g-1", PATH, id, container, "Not Found"] {
                        assert!(reason.contains(needle), "{needle} is not in {reason}");
                    }
                    assert_eq!(fx.read(PATH), raw, "{case}");
                }
                assert_eq!((fx.calls("patch"), fx.calls("insert")), (3, 0), "{case}");

                // The item is there again.
                fx.drain(&fx.gws("gws", OK), LAST);
                assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced, "{case}");
                assert_eq!((fx.calls("patch"), fx.calls("insert")), (4, 0), "{case}");
            }
        }
    }
}

#[test]
fn the_path_of_the_note_does_not_decide_how_a_missing_item_waits() {
    let rel = "tasks/active/oauth-token-scope.md";
    for code in [404, 410] {
        let plain = GONE.replace("404", &code.to_string());
        let banner = super::super::tests::gws_failure_script(code, "gone");
        let banner = banner.trim_start_matches("#!/bin/sh\n").to_string();
        for answer in [plain, banner] {
            let fx = Fixture::new();
            fx.note(rel, &task("active", "Ship it", "googleTaskId: g-1\n"));
            let record = fx.queue(OutboxOp::Upsert, rel, "g-1");
            for now in [NOW, LATER] {
                fx.drain(&fx.gws("gws", &answer), now);
                let row = fx.record(&record.id);
                assert_eq!(row.status, OutboxStatus::RetryNeeded, "{code}");
                let reason = row.last_error.unwrap();
                assert!(reason.starts_with("item_not_found: "), "{reason}");
                assert!(reason.contains(rel) && !needs_sign_in(&reason), "{reason}");
            }
            assert_eq!(fx.calls("insert"), 0, "{code}");
        }
    }
}

#[test]
fn an_edit_made_while_the_update_waits_is_sent_with_it() {
    let (fx, record, raw) = linked(OutboxOp::Upsert, "");
    fx.drain(&fx.gws("gws", GONE), NOW);
    fx.note(PATH, &raw.replace("Ship it", "Ship v2"));
    fx.drain(&fx.gws("gws", OK), LATER);
    assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("Ship v2"), 1, "{}", fx.log());
}

#[test]
fn a_new_item_is_made_only_after_the_id_was_taken_out_of_the_note() {
    for (op, id, ..) in LINKS {
        let (fx, record, _) = linked(op, "");
        fx.drain(&fx.gws("gws", GONE), NOW);
        fx.set(PATH, id, None);
        fx.drain(&fx.gws("gws", GONE), LATER);
        // The update ends without a call. A new request makes the new item.
        assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced, "{op:?}");
        assert_eq!((fx.calls("patch"), fx.calls("insert")), (1, 0), "{op:?}");
        let new = fx.queue(op, PATH, "");
        for now in [NEXT_DAY, LAST] {
            fx.drain(&fx.gws("gws", GONE), now);
        }
        assert_eq!(fx.record(&new.id).status, OutboxStatus::Synced, "{op:?}");
        assert_eq!((fx.calls("patch"), fx.calls("insert")), (1, 1), "{op:?}");
        assert!(fx.read(PATH).contains(&format!("{id}: g-new")), "{op:?}");
    }
}

#[test]
fn a_request_an_older_version_would_create_again_updates_the_id_of_its_note() {
    // That version cleared the ID of the record and left it in the note.
    let recreating = |fx: &Fixture, op| {
        fx.stored(fx.queue(op, PATH, ""), |record| {
            record.link_pending = None;
            record.status = OutboxStatus::RetryNeeded;
            record.attempts = 1;
            record.last_error = Some(
                "upsert_task_missing_recreating: {\"error\":{\"code\":404,\"message\":\"Not Found\"}}"
                    .to_string(),
            );
        })
    };
    let fx = Fixture::new();
    let raw = task("active", "Ship it", "googleTaskId: g-1\n");
    fx.note(PATH, &raw);
    let record = recreating(&fx, OutboxOp::Upsert);
    fx.drain(&fx.gws("gws", GONE), NOW);
    let row = fx.record(&record.id);
    assert_eq!(row.status, OutboxStatus::RetryNeeded, "{row:?}");
    assert_eq!(row.google_task_id, "g-1");
    assert!(row.last_error.unwrap().starts_with("item_not_found: "));
    assert_eq!((fx.calls("patch"), fx.calls("insert")), (1, 0));
    assert_eq!(fx.read(PATH), raw);
    fx.drain(&fx.gws("gws", OK), LATER);
    assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
    assert_eq!((fx.calls("patch"), fx.calls("insert")), (2, 0));

    // The next calendar sync compares an event with its note, so this one ends.
    let fx = Fixture::new();
    fx.config();
    fx.note(PATH, &event("Meet", "calendarEventId: g-1\n"));
    let record = recreating(&fx, OutboxOp::CalendarUpsert);
    settled((fx.drained(&record), fx.log()));

    // Without an ID in the note, it is an insert that did not run yet.
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = recreating(&fx, OutboxOp::Upsert);
    sent((fx.drained(&record), fx.log()), &["tasks insert"]);
}

/// An older version kept the error of the last try while it sent the next one.
#[test]
fn an_older_insert_that_stopped_during_the_call_is_not_sent_again() {
    let refused = "{\"error\":{\"code\":404,\"message\":\"Not Found\"}}";
    let banner = "Using keyring backend: keyring";
    for error in [
        refused.to_string(),
        format!("upsert_task_missing_recreating: {refused}"),
        format!("upsert_task_missing_recreating: {banner}\n{refused}"),
    ] {
        for (status, sends) in [
            (OutboxStatus::Syncing, 0),
            (OutboxStatus::Ready, 0),
            (OutboxStatus::RetryNeeded, 1),
            (OutboxStatus::AuthBlocked, 1),
        ] {
            let case = format!("{status:?} {error}");
            let fx = Fixture::new();
            fx.note(PATH, &task("active", "Ship it", ""));
            let record = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
                record.link_pending = None;
                record.status = status;
                record.attempts = 1;
                record.last_error = Some(error.clone());
            });
            let gws = fx.gws("gws", CREATED);
            if sends == 1 {
                // The person retries it, which keeps what the row says.
                let ids = Some(vec![record.id.clone()]);
                task_integrations_retry(fx.work_path(), ids, NOW.to_string()).unwrap();
            }
            for now in [NOW, LATER] {
                fx.drain(&gws, now);
            }
            assert_eq!(fx.calls("insert"), sends, "{case}: {}", fx.log());
            let row = fx.record(&record.id);
            assert_eq!(row.status == OutboxStatus::Synced, sends == 1, "{case}");
        }
        // The hold itself does not turn it into a refused one, whatever holds it.
        for status in [OutboxStatus::Syncing, OutboxStatus::Ready] {
            for notes in ["one", "none", "damaged"] {
                let case = format!("{status:?} {notes} {error}");
                let fx = Fixture::new();
                fx.note(PATH, &task("active", "Ship it", ""));
                let record = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
                    record.link_pending = None;
                    record.status = status;
                    record.attempts = 1;
                    record.last_error = Some(error.clone());
                });
                match notes {
                    "none" => fs::remove_file(fx.work().join(PATH)).unwrap(),
                    "damaged" => fx.note(PATH, "---\nstatus: [\n---\n# Ship it\n"),
                    _ => {}
                }
                let gws = fx.gws("gws", CREATED);
                fx.drain(&gws, NOW);
                fx.note(PATH, &task("active", "Ship it", ""));
                let ids = Some(vec![record.id.clone()]);
                let retry = task_integrations_retry(fx.work_path(), ids, NOW.to_string());
                assert!(retry.is_err(), "{case}: {:?}", fx.record(&record.id));
                fx.drain(&gws, LATER);
                assert_eq!(fx.calls("insert"), 0, "{case}: {}", fx.log());
            }
        }
    }
}

#[test]
fn a_stored_request_with_a_field_this_version_does_not_have_is_still_read() {
    let fx = Fixture::new();
    // An unreleased version stored the gone ID and took it out of the note.
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-old");
    let path = record_path(fx.work(), &record.id);
    let mut stored: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    stored["goneItem"] = "g-old".into();
    fs::write(&path, stored.to_string()).unwrap();
    fx.note(PATH, &fx.with_line(&record, "googleTaskListId: list-7\n"));
    let needles = ["note_unlinked", PATH, &record.id, "g-old"];
    held((fx.drained(&record), fx.log()), &needles);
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

/// The path, the file name and the title of a note do not say that it is the one of
/// an unknown insert. Only the line does.
#[test]
fn a_list_is_not_written_into_another_note_with_the_same_path_or_file_name() {
    a_link_needs_the_line(OutboxOp::Upsert, "Ship it", "googleTaskId: g-9\n");
}

#[test]
fn a_calendar_is_not_written_into_another_note_with_the_same_path_or_file_name() {
    a_link_needs_the_line(OutboxOp::CalendarUpsert, "Meet", "calendarEventId: e-9\n");
}

fn a_link_needs_the_line(op: OutboxOp, title: &str, link: &str) {
    let text = |title: &str, link: &str| match op.is_calendar() {
        true => event(title, link),
        false => task("active", title, link),
    };
    for (moved, title) in [
        ("tasks/archive/task.md", "Another one"),
        ("tasks/archive/task.md", title),
        (PATH, "Another one"),
        (PATH, title),
    ] {
        let fx = Fixture::new();
        fx.config();
        let record = unknown(&fx, op);
        let raw = text(title, link);
        fx.note(moved, &raw);
        held((fx.drained(&record), fx.log()), &[&record.id]);
        assert_eq!(fx.read(moved), raw);

        let line = format!("{}: {}\n", send_gate::request_key(op), record.id);
        fx.note(moved, &text(title, &format!("{link}{line}")));
        settled((fx.drained(&record), fx.log()));
        assert_ne!(fx.read(moved), raw, "the list or calendar is in the note");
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
    let held: Change = |record| {
        record.status = OutboxStatus::AuthBlocked;
        let text = send_gate::unknown_insert_text(record, "timed out");
        let older = text.replace("choose Today > Sync status > Refresh all", "sync again");
        assert_ne!(older, text);
        record.last_error = Some(older);
    };
    let changes = [failed, signed_out, tried, touched, held];
    for (case, change) in changes.into_iter().enumerate() {
        let fx = Fixture::new();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
            record.link_pending = None;
            change(record);
        });
        // The list tells the next step of this version before any run, and the
        // file stays as it is.
        let file = fx.record(&record.id);
        let listed = read_task_integrations(fx.work_path()).unwrap().records;
        let shown = listed[0].last_error.clone().unwrap_or_default();
        assert!(shown.contains("Sync status > Refresh all"), "{shown}");
        assert!(shown.contains(&record.id), "{shown}");
        assert_eq!(fx.record(&record.id), file, "case {case}");
        let ids = [record.id.clone()];
        let gws = fx.gws("gws", CREATED);
        fx.drain(&gws, LATER);
        let stored = fx.record(&record.id).last_error.unwrap_or_default();
        assert!(stored.contains(&record.id), "case {case}: {stored}");
        // The next run has nothing new to say.
        let before = serde_json::to_value(fx.record(&record.id)).unwrap();
        fx.drain(&gws, "2026-07-21T15:00:00+09:00");
        let after = serde_json::to_value(fx.record(&record.id)).unwrap();
        assert_eq!(after, before, "case {case}");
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
        // No other sync sends a task request.
        assert!(reason.contains("Sync status > Refresh all"), "{reason}");
        assert!(reason.contains(&record.id), "{reason}");
    }
}

#[test]
fn an_older_insert_cut_off_in_the_second_it_was_queued_is_not_sent_again() {
    for (op, key) in [
        (OutboxOp::Upsert, "googleTaskInsert"),
        (OutboxOp::CalendarUpsert, "calendarEventInsert"),
    ] {
        let fx = Fixture::new();
        fx.config();
        fx.note(PATH, &task("active", "Ship it", ""));
        let record = fx.stored(fx.queue(op, PATH, ""), |record| {
            record.link_pending = None;
            record.status = OutboxStatus::Syncing;
        });
        assert_eq!(record.created_at, record.updated_at);
        assert_eq!(record.last_error, None);
        // The recovery stores the same second again.
        let gws = fx.gws("gws", CREATED);
        for now in [NOW, LATER, NEXT_DAY] {
            fx.drain(&gws, now);
            let row = fx.record(&record.id);
            assert_eq!(fx.log(), "", "{op:?} {now}");
            assert_eq!(row.status, OutboxStatus::AuthBlocked, "{op:?} {now}");
            let reason = row.last_error.unwrap();
            assert!(reason.starts_with(PROVIDER_OUTCOME_UNKNOWN), "{reason}");
            assert!(reason.contains(&format!("{key}: {}", record.id)));
        }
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
        fx.set("tasks/active/b.md", "googleTaskInsert", Some(answered));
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
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = unknown(&fx, OutboxOp::Upsert);
    fx.note(PATH, &fx.with_line(&record, "googleTaskId: g-9\n"));
    settled((fx.drained(&record), fx.log()));
    let note = fx.read(PATH);
    assert!(note.contains("googleTaskListId: list-9"), "{note}");
    assert!(!note.contains(&record.id), "{note}");

    let fx = Fixture::new();
    fx.config();
    fx.note(PATH, &event("Meet", ""));
    let record = unknown(&fx, OutboxOp::CalendarUpsert);
    let link = format!("calendarEventId: e-9\ncalendarEventInsert: {}\n", record.id);
    fx.note(PATH, &event("Meet", &link));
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
    let line = format!("with the line \"googleTaskInsert: {}\"", record.id);
    assert!(reason.contains(&line), "{reason}");
    assert_eq!(row.status, OutboxStatus::AuthBlocked);
    assert!(!fx.read(PATH).contains("list-9") && !fx.read(other).contains("list-9"));

    fx.set(PATH, "googleTaskInsert", Some(&record.id));
    settled((fx.drained(&record), fx.log()));
    assert!(fx.read(PATH).contains("list-9"));
    assert!(!fx.read(other).contains("list-9"));
}

/// Two requests know a note with this name, and the ID written by hand does not say
/// which of them made its item.
#[test]
fn an_id_by_hand_does_not_end_one_of_two_unknown_inserts() {
    const OTHER: &str = "tasks/backlog/task.md";
    for (list, chosen) in [
        (Some("list-8"), false),
        (Some("list-8"), true),
        (None, false),
    ] {
        let fx = Fixture::new();
        let first = unknown(&fx, OutboxOp::Upsert);
        let second = fx.stored(fx.queue(OutboxOp::Upsert, OTHER, ""), |record| {
            record.google_task_list_id = list.map(str::to_string);
            record.status = OutboxStatus::AuthBlocked;
            record.last_error = Some(send_gate::unknown_insert_text(record, ""));
        });
        let raw = task("backlog", "Ship it", "googleTaskId: g-9\n");
        fx.note(OTHER, &raw);
        let gws = fx.gws("gws", OK);
        let clear = |record: &OutboxRecord, reason: &str| {
            let line = format!("googleTaskInsert: {}", record.id);
            assert!(reason.contains(&line), "{}: {reason}", record.id);
        };
        for record in [&first, &second] {
            if chosen {
                // A chosen row keeps its record, and the run says why.
                let outcome = fx.drain_ids(&gws, NOW, &[&record.id]).unwrap();
                clear(record, &outcome.unfinished[0].reason);
            } else {
                fx.drain(&gws, NOW);
                clear(record, &fx.record(&record.id).last_error.unwrap());
            }
        }
        assert_eq!((fx.read(OTHER), fx.log()), (raw, String::new()));
        for record in [&first, &second] {
            assert_eq!(fx.record(&record.id).status, OutboxStatus::AuthBlocked);
        }

        // Its line says which one it is.
        fx.set(OTHER, "googleTaskInsert", Some(&first.id));
        settled((fx.drained(&first), fx.log()));
        let note = fx.read(OTHER);
        assert!(note.contains("googleTaskListId: list-9"), "{note}");
        // The other one sends nothing and leaves the note alone.
        fx.drain(&gws, NOW);
        assert_eq!((fx.read(OTHER), fx.log()), (note, String::new()));
    }
}

/// Two requests cannot have made the same item.
#[test]
fn the_id_that_another_request_got_does_not_end_an_unknown_insert() {
    const OTHER: &str = "tasks/backlog/other.md";
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let got = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
        record.google_task_id = "g-9".to_string();
        record.link_pending = Some(true);
        record.status = OutboxStatus::RetryNeeded;
        record.next_retry_at = Some(LATER.to_string());
    });
    let record = fx.stored(fx.queue(OutboxOp::Upsert, OTHER, ""), |record| {
        record.status = OutboxStatus::AuthBlocked;
        record.last_error = Some(send_gate::unknown_insert_text(record, ""));
    });
    let raw = fx.with_line(&record, "googleTaskId: g-9\n");
    fx.note(OTHER, &raw);
    held((fx.drained(&record), fx.log()), &[OTHER, "g-9", &got.id]);
    assert_eq!(fx.read(OTHER), raw);

    fx.set(OTHER, "googleTaskId", Some("g-8"));
    settled((fx.drained(&record), fx.log()));
}

/// The line of the unknown insert says nothing about an item that another request got.
#[test]
fn a_completion_does_not_take_the_list_of_an_insert_that_made_another_item() {
    const OTHER: &str = "tasks/backlog/other.md";
    let fx = Fixture::new();
    fx.note(PATH, &task("active", "Ship it", ""));
    let got = fx.stored(fx.queue(OutboxOp::Upsert, PATH, ""), |record| {
        record.google_task_id = "g-9".to_string();
        record.google_task_list_id = Some("list-b".to_string());
        record.link_pending = Some(true);
        record.status = OutboxStatus::RetryNeeded;
        record.next_retry_at = Some(LATER.to_string());
    });
    let insert = fx.stored(fx.queue(OutboxOp::Upsert, OTHER, ""), |record| {
        record.google_task_list_id = Some("list-a".to_string());
        record.status = OutboxStatus::AuthBlocked;
        record.last_error = Some(send_gate::unknown_insert_text(record, ""));
    });
    let link = format!("googleTaskId: g-9\ngoogleTaskInsert: {}\n", insert.id);
    fx.note(OTHER, &task("done", "Other", &link));
    for list in [None, Some("list-b".to_string())] {
        let record = fx.stored(fx.queue(OutboxOp::Complete, OTHER, "g-9"), |record| {
            record.google_task_list_id = list.clone();
        });
        // The same while the row that got the item cannot be read.
        let row = format!(".maru/today/outbox/{}.json", got.id);
        let stored = fx.read(&row);
        fx.note(&row, "{");
        let reason = fx.held_alone(&fx.gws("gws", OK), NOW, &record);
        assert!(reason.contains(&got.id), "{reason}");
        fx.note(&row, &stored);

        let reason = fx.held_alone(&fx.gws("gws", OK), NOW, &record);
        for needle in [OTHER, "g-9", &got.id, &insert.id] {
            assert!(reason.contains(needle), "{needle}: {reason}");
        }
        assert_eq!(fx.log(), "");
    }
}

/// The open insert into another list is known only by its row, which cannot be read.
#[test]
fn a_completion_waits_for_a_damaged_row_that_may_name_its_list() {
    let fx = Fixture::new();
    fx.note(PATH, &task("done", "Ship it", "googleTaskId: g-9\n"));
    let record = fx.queue(OutboxOp::Complete, PATH, "g-9");
    fx.note(".maru/today/outbox/damaged.json", "{");
    let reason = fx.held_alone(&fx.gws("gws", OK), NOW, &record);
    assert!(reason.contains("damaged.json"), "{reason}");

    // The note says it itself.
    fx.set(PATH, "googleTaskListId", Some("list-3"));
    sent((fx.drained(&record), fx.log()), &["list-3", "g-9"]);
}

/// The note of the unknown insert keeps its line and gets no list while a row that
/// may have made its item cannot be read.
#[test]
fn an_unknown_insert_does_not_end_while_a_damaged_row_may_have_made_the_item() {
    for (op, container) in [
        (OutboxOp::Upsert, "googleTaskListId: list-9"),
        (OutboxOp::CalendarUpsert, "calendarId: c-9"),
    ] {
        let fx = Fixture::new();
        fx.config();
        let insert = unknown(&fx, op);
        let raw = if op.is_calendar() {
            let line = format!("calendarEventId: g-9\ncalendarEventInsert: {}\n", insert.id);
            event("Meet", &line)
        } else {
            fx.with_line(&insert, "googleTaskId: g-9\n")
        };
        fx.note(PATH, &raw);
        let damaged = ".maru/today/outbox/damaged.json";
        fx.note(damaged, "{");
        let reason = fx.held_alone(&fx.gws("gws", OK), NOW, &insert);
        assert!(reason.contains("damaged.json"), "{reason}");
        assert!(!reason.contains("nothing was sent"), "{reason}");
        assert_eq!(fx.read(PATH), raw);

        fs::remove_file(fx.work().join(damaged)).unwrap();
        settled((fx.drained(&fx.record(&insert.id)), fx.log()));
        assert!(fx.read(PATH).contains(container));
    }
}

/// The scan must not store its own calendar for an event of another one.
#[test]
fn a_scan_does_not_adopt_an_event_while_a_damaged_row_may_name_its_calendar() {
    let fx = Fixture::new();
    fx.config();
    let damaged = ".maru/today/outbox/damaged.json";
    for line in ["", "calendarEventInsert: damaged\n"] {
        fx.note(
            PATH,
            &event("Meet", &format!("calendarEventId: g-9\n{line}")),
        );
        fx.note(damaged, "{");
        let gws = Some(fx.gws("gws", OK));
        let run = crate::calendar_sync::calendar_sync_run(
            fx.work_path(),
            None,
            gws,
            NOW.to_string(),
            false,
        );
        let run = run.unwrap();
        assert_eq!((run.adopted, run.pending), (0, 1), "{line}");
        let reason = run.changes[0].reason.clone().unwrap();
        assert!(reason.contains("damaged.json"), "{reason}");
        assert!(!crate::calendar_sync::ledger_path(fx.work()).exists());
        assert_eq!(fx.log(), "");
    }
}

#[test]
fn an_event_update_does_not_take_the_calendar_of_an_insert_that_made_another_event() {
    const OTHER: &str = "tasks/backlog/other.md";
    for op in [OutboxOp::CalendarUpsert, OutboxOp::CalendarDelete] {
        let fx = Fixture::new();
        fx.config();
        fx.note(PATH, &event("Meet", ""));
        let got = fx.stored(fx.queue(OutboxOp::CalendarUpsert, PATH, ""), |record| {
            record.google_task_id = "g-9".to_string();
            record.calendar_id = Some("c-b".to_string());
            record.link_pending = Some(true);
            record.status = OutboxStatus::RetryNeeded;
            record.next_retry_at = Some(LATER.to_string());
        });
        let insert = fx.stored(fx.queue(OutboxOp::CalendarUpsert, OTHER, ""), |record| {
            record.calendar_id = Some("c-a".to_string());
            record.status = OutboxStatus::AuthBlocked;
            record.last_error = Some(send_gate::unknown_insert_text(record, ""));
        });
        let status = match op {
            OutboxOp::CalendarDelete => "status: cancelled\n",
            _ => "",
        };
        let link = format!(
            "{status}calendarEventId: g-9\ncalendarEventInsert: {}\n",
            insert.id
        );
        fx.note(OTHER, &event("Other", &link));
        let record = fx.queue(op, OTHER, "g-9");
        let row = format!(".maru/today/outbox/{}.json", got.id);
        let stored = fx.read(&row);
        fx.note(&row, "{");
        fx.held_alone(&fx.gws("gws", OK), NOW, &record);
        fx.note(&row, &stored);

        let reason = fx.held_alone(&fx.gws("gws", OK), NOW, &record);
        for needle in [OTHER, "g-9", &insert.id] {
            assert!(reason.contains(needle), "{op:?} {needle}: {reason}");
        }
        assert!(op == OutboxOp::CalendarDelete || reason.contains(&got.id));
        assert_eq!(fx.log(), "", "{op:?}");
    }
}

/// An insert without a list went to the default one, which is not the list that the
/// settings name by now.
#[test]
fn an_insert_without_a_list_may_have_made_the_item_in_the_default_one() {
    let fx = Fixture::new();
    let insert = fx.stored(unknown(&fx, OutboxOp::Upsert), |record| {
        record.google_task_list_id = None;
    });
    let raw = task("active", "Ship it", "googleTaskId: g-9\n");
    fx.note(PATH, &raw);
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-9");
    let row = fx.drained(&record);
    let needles = ["container_unknown", PATH, &insert.id, "@default"];
    held((row, fx.log()), &needles);
    assert_eq!(fx.read(PATH), raw);

    fx.set(PATH, "googleTaskListId", Some("list-3"));
    fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
    sent((fx.drained(&record), fx.log()), &["list-3", "g-9"]);

    // The line says that the insert made it, and the note keeps that list.
    fx.note(PATH, &fx.with_line(&insert, "googleTaskId: g-9\n"));
    let record = fx.queue(OutboxOp::Upsert, PATH, "g-9");
    sent((fx.drained(&record), fx.log()), &["@default", "g-9"]);
    assert_eq!(fx.record(&insert.id).status, OutboxStatus::Synced);
    assert!(fx.read(PATH).contains("googleTaskListId: \"@default\"\n"));

    // A request without a list goes to the same one.
    fx.note(PATH, &task("done", "Ship it", "googleTaskId: g-9\n"));
    let record = fx.stored(fx.queue(OutboxOp::Complete, PATH, "g-9"), |record| {
        record.google_task_list_id = None;
    });
    sent((fx.drained(&record), fx.log()), &["@default", "completed"]);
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
fn an_update_goes_to_the_list_its_note_names_by_now() {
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
fn an_update_goes_to_the_calendar_its_note_names_by_now() {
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

/// Only Google's own code says that it does not have the event.
#[test]
fn a_failed_delete_that_only_mentions_not_found_keeps_the_event_of_the_note() {
    for answer in [
        "echo 'gws binary not found' >&2; exit 127\n",
        "echo '{\"error\":{\"code\":500,\"message\":\"backend not found\"}}'; exit 1\n",
    ] {
        let fx = Fixture::new();
        fx.config();
        let raw = task("active", "Meet", "calendarEventId: e-1\n");
        fx.note(PATH, &raw);
        let record = fx.queue(OutboxOp::CalendarDelete, PATH, "e-1");
        fx.drain(&fx.gws("gws", answer), NOW);
        assert_eq!(fx.record(&record.id).status, OutboxStatus::RetryNeeded);
        assert_eq!(fx.read(PATH), raw, "{answer}");
    }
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
    fx.note(moved, &fx.with_line(&record, "googleTaskId: g-9\n"));
    settled((fx.drained(&record), fx.log()));
    assert!(fx.read(moved).contains("googleTaskListId: list-9"));
}

/// The ID that the person wrote may be the item of the open insert, which is in
/// another list or calendar. Google would not find it in the one of these requests.
#[test]
fn a_request_beside_an_unknown_insert_waits_for_its_line() {
    const MOVED: &str = "tasks/done/task.md";
    for (op, status) in [
        (OutboxOp::Upsert, "active"),
        (OutboxOp::Complete, "done"),
        (OutboxOp::Reopen, "active"),
        (OutboxOp::CalendarUpsert, "active"),
        (OutboxOp::CalendarDelete, "cancelled"),
    ] {
        for by_line in [true, false] {
            let fx = Fixture::new();
            let own = "        own: { id: c-9, label: Own }\n      read_only:";
            let config = super::note_check::CONFIG.replace("      read_only:", own);
            fx.note("workspace.config.yaml", &config);
            let calendar = op.is_calendar();
            let (insert, id, field, own) = if calendar {
                (
                    OutboxOp::CalendarUpsert,
                    "calendarEventId",
                    "calendarId",
                    "c-9",
                )
            } else {
                (
                    OutboxOp::Upsert,
                    "googleTaskId",
                    "googleTaskListId",
                    "list-9",
                )
            };
            let insert = unknown(&fx, insert);
            let raw = match calendar {
                true => event("Meet", &format!("status: {status}\n{id}: g-9\n")),
                false => task(status, "Ship it", &format!("{id}: g-9\n")),
            };
            fx.note(MOVED, &raw);
            let record = fx.queue(op, PATH, "g-9");
            let row = fx.drained(&record);
            held(
                (row, fx.log()),
                &["container_unknown", MOVED, &insert.id, own],
            );
            assert_eq!(fx.read(MOVED), raw, "{op:?}");

            let (key, value) = match by_line {
                true => (send_gate::request_key(insert.op), insert.id.as_str()),
                false => (field, own),
            };
            fx.set(MOVED, key, Some(value));
            fx.stored(fx.record(&record.id), |record| record.next_retry_at = None);
            let row = fx.drained(&record);
            let log = fx.log();
            assert!(
                !log.contains("list-7") && !log.contains("insert"),
                "{op:?}: {log}"
            );
            if op != OutboxOp::CalendarDelete {
                assert!(log.contains(own), "{op:?} {by_line}: {log} {row:?}");
            }
        }
    }
}

#[test]
fn an_insert_that_ends_unsent_takes_its_line_out_of_the_note() {
    let fx = Fixture::new();
    fx.config();
    let record = fx.queue(OutboxOp::CalendarUpsert, PATH, "");
    // An earlier try left its line, and the person cancels the event before the next.
    let line = format!("status: cancelled\ncalendarEventInsert: {}\n", record.id);
    fx.note(PATH, &event("Meet", &line));
    fx.drain(&fx.gws("gws", CREATED), LATER);
    assert_eq!(fx.log(), "");
    let row = fx.record(&record.id);
    assert_eq!(row.status, OutboxStatus::Synced, "{row:?}");
    assert!(!fx.read(PATH).contains(&record.id), "{}", fx.read(PATH));
}

#[test]
fn a_copy_made_during_a_refused_insert_keeps_the_line_for_a_choice() {
    let copy = "tasks/active/copy.md";
    let fx = Fixture::new();
    let record = refused_while(
        &fx,
        &format!("grep -q googleTaskInsert {PATH} && cp {PATH} {copy}"),
    );
    held((fx.drained(&record), fx.log()), &[PATH, copy, &record.id]);
    for rel in [PATH, copy] {
        assert!(fx.read(rel).contains(&record.id), "{}", fx.read(rel));
    }
}

/// Refuses the insert after `during` ran in the workspace, and says what the next
/// run makes of the request.
fn refused_while(fx: &Fixture, during: &str) -> OutboxRecord {
    fx.note(PATH, &task("active", "Ship it", ""));
    let record = fx.queue(OutboxOp::Upsert, PATH, "");
    let body = format!(
        "cd '{}' && {during}\necho '{{\"error\":{{\"code\":400,\"message\":\"Invalid Value\"}}}}'; exit 1\n",
        fx.work().display(),
    );
    fx.drain(&fx.gws("gws", &body), NOW);
    fx.stored(fx.record(&record.id), |record| record.next_retry_at = None)
}

/// The order in which the folders are read must not matter.
#[test]
#[cfg(unix)]
fn a_copy_that_keeps_the_line_of_a_refused_insert_is_not_sent() {
    use std::os::unix::fs::PermissionsExt;
    for dir in ["calendar", "tasks/backlog", "tasks/done", "tasks/z"] {
        let fx = Fixture::new();
        let copy = format!("{dir}/copy.md");
        let row = refused_while(
            &fx,
            &format!("mkdir -p {dir} && cp {PATH} {copy} && chmod 500 {dir}"),
        );
        let open = fs::Permissions::from_mode(0o700);
        fs::set_permissions(fx.work().join(dir), open).unwrap();
        let error = row.last_error.as_deref().unwrap_or_default();
        assert!(error.contains("Invalid Value"), "{error}");
        held((fx.drained(&row), fx.log()), &[PATH, &copy, &row.id]);
    }
}

/// Neither note is at the path of the call, so only a person can say which one is
/// the item.
#[test]
fn a_note_copied_and_moved_during_a_refused_insert_keeps_the_line_for_a_choice() {
    let (copy, moved) = ("tasks/done/copy.md", "tasks/active/moved.md");
    let fx = Fixture::new();
    let row = refused_while(
        &fx,
        &format!("mkdir -p tasks/done && cp {PATH} {copy} && mv {PATH} {moved}"),
    );
    held((fx.drained(&row), fx.log()), &[moved, copy, &row.id]);

    let line = format!("googleTaskInsert: {}\n", row.id);
    fs::write(fx.work().join(copy), fx.read(copy).replace(&line, "")).unwrap();
    let row = fx.stored(fx.record(&row.id), |record| record.next_retry_at = None);
    let row = fx.drained(&row);
    assert_eq!(row.status, OutboxStatus::Synced, "{:?}", row.last_error);
    assert_eq!(fx.calls("insert"), 1);
    assert!(fx.read(moved).contains("googleTaskId: "));
    assert!(!fx.read(copy).contains("googleTaskId: "));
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
    let work = fx.work();
    let workspace = crate::atask_lock::AtaskWorkspaceLock::acquire(work).unwrap();
    let conflict = |op| {
        with_path_transactions(outbox_transaction_request(work).unwrap(), |lease| {
            send_gate::replace_note(&workspace, lease, work, op, PATH, "older", "new")
        })
        .unwrap_err()
    };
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
        "cd '{}' && sed 's/^status.*/bad: [/' {PATH} > {broken}\necho '{{\"error\":{{\"code\":404,\"message\":\"Not Found\"}}}}'; exit 1\n",
        fx.work().display(),
    );
    fx.drain(&fx.gws("gws", &body), NOW);
    let text = fx.record(&record.id).last_error.unwrap();
    for needle in ["Not Found", "cannot remove the line", broken] {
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
fn a_corrected_list_gets_the_update() {
    let (fx, record, _) = linked(OutboxOp::Upsert, "googleTaskListId: list-7\n");
    fx.drain(&fx.gws("gws", GONE), NOW);
    let reason = fx.record(&record.id).last_error.unwrap();
    assert!(reason.contains("in list-7"), "{reason}");
    fx.set(PATH, "googleTaskListId", Some("list-8"));
    let _ = fs::remove_file(&fx.calls);
    fx.drain(&fx.gws("gws", OK), LATER);
    sent(
        (fx.record(&record.id), fx.log()),
        &["patch", "list-8", "g-1"],
    );
}

#[test]
fn a_corrected_id_ends_the_request_and_the_next_change_goes_there() {
    for (op, id, ..) in LINKS {
        let (fx, record, _) = linked(op, "");
        fx.drain(&fx.gws("gws", GONE), NOW);
        let reason = fx.record(&record.id).last_error.unwrap();
        assert!(reason.contains("ends without a call"), "{reason}");
        fx.set(PATH, id, Some("g-2"));
        let raw = fx.read(PATH);
        let _ = fs::remove_file(&fx.calls);
        fx.drain(&fx.gws("gws", OK), LATER);
        settled((fx.record(&record.id), fx.log()));
        assert_eq!(fx.read(PATH), raw);

        let next = fx.queue(op, PATH, "g-2");
        fx.drain(&fx.gws("gws", OK), NEXT_DAY);
        sent((fx.record(&next.id), fx.log()), &["patch", "g-2"]);
    }
}

#[test]
fn a_corrected_calendar_gets_the_update() {
    let main = "        main: { id: c-main, label: Main }\n";
    let other = format!(
        "{main}        other: {{ id: c-8, label: Other }}\n        \"678\": {{ id: c-6, label: Digits }}\n"
    );
    for (named, calendar) in [
        ("calendarId: main", "c-main"),
        ("calendarId: c-main", "c-main"),
        ("calendarId: other", "c-8"),
        ("calendarId: c-8", "c-8"),
        // YAML reads digits without quotes as a number.
        ("calendarId: 678", "c-6"),
        ("calendar_id: 678", "c-6"),
    ] {
        let (fx, record, raw) = linked(OutboxOp::CalendarUpsert, "calendarId: main\n");
        fx.note("workspace.config.yaml", &CONFIG.replace(main, &other));
        fx.drain(&fx.gws("gws", GONE), NOW);
        let reason = fx.record(&record.id).last_error.unwrap();
        assert!(reason.contains("in c-main"), "{reason}");
        fx.note(PATH, &raw.replace("calendarId: main", named));
        let _ = fs::remove_file(&fx.calls);
        fx.drain(&fx.gws("gws", OK), LATER);
        sent(
            (fx.record(&record.id), fx.log()),
            &["patch", calendar, "g-1"],
        );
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
fn a_missing_item_does_not_say_what_the_line_without_the_id_means() {
    let (fx, record, _) = linked(OutboxOp::Upsert, "");
    fx.drain(&fx.gws("gws", GONE), NOW);
    fx.note(PATH, &fx.with_line(&record, "googleTaskListId: list-7\n"));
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

pub(super) const NEXT_DAY: &str = "2026-07-22T12:00:00+09:00";
const LAST: &str = "2026-07-23T12:00:00+09:00";

/// A note with the item `g-1`, and an update of that item.
fn linked(op: OutboxOp, extra: &str) -> (Fixture, OutboxRecord, String) {
    let fx = Fixture::new();
    fx.config();
    let raw = if op.is_calendar() {
        event("Meet", &format!("calendarEventId: g-1\n{extra}"))
    } else {
        task("active", "Ship it", &format!("googleTaskId: g-1\n{extra}"))
    };
    fx.note(PATH, &raw);
    let record = fx.queue(op, PATH, "g-1");
    (fx, record, raw)
}

#[test]
fn a_copy_that_comes_while_the_update_waits_holds_it() {
    for (op, ..) in LINKS {
        for crlf in [false, true] {
            let (fx, record, raw) = linked(op, "");
            fx.drain(&fx.gws("gws", GONE), NOW);
            let copy = if crlf { raw.replace('\n', "\r\n") } else { raw };
            fx.note(COPY, &copy);
            fx.drain(&fx.gws("gws", OK), LATER);
            let row = fx.record(&record.id);
            assert_eq!(row.status, OutboxStatus::RetryNeeded);
            let reason = row.last_error.unwrap();
            for needle in ["g-1", COPY] {
                assert!(reason.contains(needle), "{needle} is not in {reason}");
            }
            assert_eq!(fx.read(COPY), copy);

            fs::remove_file(fx.work().join(COPY)).unwrap();
            fx.drain(&fx.gws("gws", OK), NEXT_DAY);
            assert_eq!(fx.record(&record.id).status, OutboxStatus::Synced);
            assert_eq!((fx.calls("patch"), fx.calls("insert")), (2, 0));
        }
    }
}

#[test]
fn two_notes_of_a_missing_item_make_no_new_one() {
    for (op, id, ..) in LINKS {
        let (fx, first, raw) = linked(op, "");
        fx.drain(&fx.gws("gws", GONE), NOW);
        fx.note(COPY, &raw);
        let second = fx.queue(op, COPY, "g-1");
        for now in [LATER, NEXT_DAY] {
            fx.drain(&fx.gws("gws", GONE), now);
        }
        assert_eq!((fx.calls("patch"), fx.calls("insert")), (1, 0), "{op:?}");
        for row in [&first, &second].map(|record| fx.record(&record.id)) {
            assert_eq!(row.status, OutboxStatus::RetryNeeded);
            let reason = row.last_error.unwrap();
            for needle in ["g-1", PATH, COPY] {
                assert!(reason.contains(needle), "{needle} is not in {reason}");
            }
        }

        // The person says which note is the item.
        fx.set(PATH, id, None);
        for now in [LAST, "2026-07-24T12:00:00+09:00"] {
            fx.drain(&fx.gws("gws", OK), now);
        }
        for row in [&first, &second].map(|record| fx.record(&record.id)) {
            assert_eq!(row.status, OutboxStatus::Synced, "{op:?}: {row:?}");
        }
        assert_eq!(fx.calls("insert"), 0, "{op:?}: {}", fx.log());
        assert!(!fx.read(PATH).contains("g-1"));
        assert!(fx.read(COPY).contains("g-1"));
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
