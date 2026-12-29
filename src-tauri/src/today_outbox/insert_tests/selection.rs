//! The sync sends only the requests the person chose (#782).

use super::*;

const HOUR_LATER: &str = "2026-07-21T10:00:00+09:00";

impl Fixture {
    fn drain_ids(&self, gws: &str, now: &str, ids: &[&str]) -> Result<DrainOutcome, String> {
        let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        drain_counting(
            self.work_path(),
            now.to_string(),
            Some(gws.to_string()),
            Some(&ids),
            |_| true,
        )
    }

    /// A saved request in the given state, with its note.
    fn row(&self, rel: &str, status: OutboxStatus, error: Option<&str>) -> OutboxRecord {
        self.note(rel, NOTE);
        let mut row = self.insert(rel);
        row.status = status;
        row.last_error = error.map(ToString::to_string);
        write_record(self.work(), &row).unwrap();
        row
    }

    fn bytes(&self, id: &str) -> Vec<u8> {
        fs::read(record_path(self.work(), id)).unwrap()
    }
}

#[test]
fn a_chosen_request_is_sent_without_the_others() {
    let fx = Fixture::new();
    let due = OutboxStatus::RetryNeeded;
    let chosen = fx.row("tasks/active/chosen.md", due, Some("HTTP 503"));
    let failed = fx.row("tasks/active/failed.md", due, Some("HTTP 503"));
    let ready = fx.row("tasks/active/ready.md", OutboxStatus::Ready, None);
    let before = (fx.bytes(&failed.id), fx.bytes(&ready.id));

    let outcome = fx
        .drain_ids(&fx.gws("gws", CREATED), LATER, &[&chosen.id])
        .unwrap();
    assert_eq!((outcome.drained, outcome.failed), (1, 0));
    assert_eq!(fx.calls("insert"), 1);
    assert_eq!(fx.record(&chosen.id).status, OutboxStatus::Synced);
    assert_eq!((fx.bytes(&failed.id), fx.bytes(&ready.id)), before);
}

#[test]
fn an_empty_or_unknown_choice_sends_nothing() {
    let fx = Fixture::new();
    let row = fx.row("tasks/active/task.md", OutboxStatus::Ready, None);
    let before = fx.bytes(&row.id);
    let gws = fx.gws("gws", CREATED);

    assert_eq!(fx.drain_ids(&gws, LATER, &[]).unwrap().drained, 0);
    assert_eq!(fx.drain_ids(&gws, LATER, &["gone"]).unwrap().drained, 0);
    assert_eq!((fx.calls(""), fx.bytes(&row.id)), (0, before));

    // An ID that is gone does not stop the others.
    let outcome = fx.drain_ids(&gws, LATER, &["gone", &row.id]).unwrap();
    assert_eq!(outcome.drained, 1);
}

#[test]
fn a_chosen_request_is_sent_although_it_is_blocked_or_waits_for_its_next_try() {
    let fx = Fixture::new();
    let blocked = fx.row(
        "tasks/active/list.md",
        OutboxStatus::AuthBlocked,
        Some("invalid task list"),
    );
    let mut waiting = fx.row(
        "tasks/active/later.md",
        OutboxStatus::RetryNeeded,
        Some("HTTP 503"),
    );
    waiting.next_retry_at = Some(LATER.to_string());
    write_record(fx.work(), &waiting).unwrap();
    let gws = fx.gws("gws", CREATED);

    assert_eq!(fx.drain(&gws, HOUR_LATER).drained, 0);
    let ids = [blocked.id.as_str(), &waiting.id];
    assert_eq!(fx.drain_ids(&gws, HOUR_LATER, &ids).unwrap().drained, 2);

    // A synced request is not sent again.
    assert_eq!(fx.drain_ids(&gws, HOUR_LATER, &ids).unwrap().drained, 0);
    assert_eq!(fx.calls("insert"), 2);
}

#[test]
fn a_held_request_stays_as_it_is_and_does_not_stop_the_others() {
    let fx = Fixture::new();
    fx.note("tasks/active/held.md", NOTE);
    let held = fx.insert("tasks/active/held.md").id;
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    let next = fx.row(
        "tasks/active/next.md",
        OutboxStatus::RetryNeeded,
        Some("HTTP 503"),
    );
    let before = fx.bytes(&held);
    let reason = fx.record(&held).last_error.unwrap();
    let gws = fx.gws("gws", CREATED);

    let outcome = fx.drain_ids(&gws, LATER, &[&held, &next.id]).unwrap();
    assert_eq!(
        (outcome.drained, outcome.blocked, outcome.unconfirmed),
        (1, 1, 1)
    );
    assert_eq!(outcome.blocked_reasons.get(&held), Some(&reason));
    assert_eq!(fx.record(&next.id).status, OutboxStatus::Synced);
    assert_eq!(fx.bytes(&held), before);
    assert_eq!(fx.calls("insert"), 2, "the unknown result and the new one");

    // The note has the ID now, so the request ends without a call.
    fx.set("tasks/active/held.md", "googleTaskId", Some("g-1"));
    assert_eq!(fx.drain_ids(&gws, LATER, &[&held]).unwrap().drained, 1);
    assert_eq!(fx.calls("insert"), 2);
}

#[test]
fn a_chosen_request_without_an_id_is_not_sent_after_google_may_have_done_it() {
    let fx = Fixture::new();
    let gws = fx.gws("gws", CREATED);
    for (rel, error) in [
        ("tasks/active/old.md", PROVIDER_LOCAL_COMMIT_FAILED),
        ("tasks/active/new.md", PROVIDER_OUTCOME_UNKNOWN),
    ] {
        let error = format!("{error} the note changed");
        let row = fx.row(rel, OutboxStatus::AuthBlocked, Some(&error));
        let before = fx.bytes(&row.id);

        let outcome = fx.drain_ids(&gws, HOUR_LATER, &[&row.id]).unwrap();
        assert_eq!((outcome.drained, outcome.blocked), (0, 1), "{error}");
        assert_eq!(outcome.blocked_reasons.get(&row.id), Some(&error));
        assert_eq!((fx.calls(""), fx.bytes(&row.id)), (0, before), "{error}");
    }
}

#[test]
fn a_blocked_request_that_must_wait_keeps_its_record() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    fx.insert("tasks/active/task.md");
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    // The earlier insert of this note was not chosen, and still counts.
    let mut blocked = fx.insert("tasks/active/task.md");
    blocked.status = OutboxStatus::AuthBlocked;
    blocked.last_error = Some("invalid task list".into());
    write_record(fx.work(), &blocked).unwrap();
    let before = fx.bytes(&blocked.id);

    let outcome = fx
        .drain_ids(&fx.gws("gws", CREATED), LATER, &[&blocked.id])
        .unwrap();
    assert_eq!((outcome.drained, outcome.blocked), (0, 1));
    assert!(!outcome.sign_in_required);
    assert!(outcome.blocked_reasons[&blocked.id].starts_with("insert_waits"));
    assert_eq!(fx.calls("insert"), 1);
    assert_eq!(fx.bytes(&blocked.id), before);
}

#[test]
fn chosen_requests_keep_their_records_while_gws_is_missing() {
    let fx = Fixture::new();
    let blocked = fx.row(
        "tasks/active/list.md",
        OutboxStatus::AuthBlocked,
        Some("invalid task list"),
    );
    let failed = fx.row(
        "tasks/active/later.md",
        OutboxStatus::RetryNeeded,
        Some("HTTP 503"),
    );
    let before = (fx.bytes(&blocked.id), fx.bytes(&failed.id));
    let missing = fx.work().join("no-gws").to_string_lossy().into_owned();

    let error = fx
        .drain_ids(&missing, LATER, &[&blocked.id, &failed.id])
        .unwrap_err();
    assert!(error.starts_with("cli_missing"), "{error}");
    assert!(
        error.contains(&missing) && error.contains("gws path"),
        "{error}"
    );
    assert_eq!((fx.bytes(&blocked.id), fx.bytes(&failed.id)), before);
}
