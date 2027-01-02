//! The sync sends only the requests the person chose (#782).

use super::write_back::NEXT_DAY;
use super::*;

const HOUR_LATER: &str = "2026-07-21T10:00:00+09:00";

impl Fixture {
    pub(super) fn drain_ids(
        &self,
        gws: &str,
        now: &str,
        ids: &[&str],
    ) -> Result<DrainOutcome, String> {
        let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        drain_counting(
            self.work_path(),
            now.to_string(),
            Some(gws.to_string()),
            Some(&ids),
            |_| true,
        )
    }

    /// The answer to a run with only this request, which must be held without a call.
    #[track_caller]
    pub(super) fn held_alone(&self, gws: &str, now: &str, record: &OutboxRecord) -> String {
        let before = self.log();
        let mut outcome = self.drain_ids(gws, now, &[&record.id]).unwrap();
        assert_eq!(self.log(), before, "no call");
        assert_eq!(outcome.blocked, 1);
        assert_ne!(self.record(&record.id).status, OutboxStatus::Synced);
        outcome.unfinished.remove(0).reason
    }

    /// The screen tells by this whether something else has changed a row since.
    fn as_left(&self, outcome: DrainOutcome, now: &str) -> DrainOutcome {
        for entry in &outcome.unfinished {
            let Ok(row) = read_record(self.work(), &entry.id) else {
                continue;
            };
            assert!(entry.updated_at.is_some(), "{entry:?}");
            if row.updated_at != now {
                assert_eq!(entry.updated_at.as_ref(), Some(&row.updated_at));
                assert_eq!(entry.attempts, row.attempts);
            }
        }
        outcome
    }

    /// The answer of the panel, which has an entry for each unfinished row.
    fn report(&self, gws: &str, rows: &[&OutboxRecord]) -> DrainOutcome {
        let ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        let outcome = drain_reporting(
            self.work_path(),
            LATER.to_string(),
            Some(gws.to_string()),
            Some(&ids),
            |_| true,
        );
        self.as_left(outcome.unwrap(), LATER)
    }

    /// The answer to a run with every due request, also when an error ended it.
    pub(super) fn run(&self, gws: &str, now: &str) -> DrainOutcome {
        let gws = Some(gws.to_string());
        let outcome = drain_reporting(self.work_path(), now.to_string(), gws, None, |_| true);
        self.as_left(outcome.unwrap(), now)
    }

    /// A saved request in the given state, with its note.
    pub(super) fn row(&self, rel: &str, status: OutboxStatus, error: Option<&str>) -> OutboxRecord {
        self.note(rel, NOTE);
        let mut row = self.insert(rel);
        row.status = status;
        row.last_error = error.map(ToString::to_string);
        write_record(self.work(), &row).unwrap();
        row
    }

    /// Make `row` an update, and a gws in whose call its note gets another ID.
    /// The run then stops with an error at this row.
    fn relinked_during_the_call(&self, row: &mut OutboxRecord) -> String {
        row.google_task_id = "g-1".into();
        write_record(self.work(), row).unwrap();
        self.set(&row.task_path, "googleTaskId", Some("g-1"));
        let note = self.work().join(&row.task_path);
        self.gws(
            "gws-relink",
            &format!(
                "case \"$*\" in *patch*) sed -i.bak 's/g-1/g-other/' '{}';; esac\n{CREATED}",
                note.display()
            ),
        )
    }

    pub(super) fn bytes(&self, id: &str) -> Vec<u8> {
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
    let gws = fx.gws("gws", CREATED_EACH);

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
    assert_eq!(outcome.reason_of(&held), Some(&reason));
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
        assert_eq!(outcome.reason_of(&row.id), Some(&error));
        assert_eq!((fx.calls(""), fx.bytes(&row.id)), (0, before), "{error}");
    }
}

#[test]
fn a_chosen_request_that_must_wait_keeps_its_record() {
    // "author" must not read as a sign-in problem.
    let rel = "tasks/active/author.md";
    for (status, error) in [
        (OutboxStatus::AuthBlocked, Some("invalid task list")),
        (OutboxStatus::RetryNeeded, Some("HTTP 503")),
        (OutboxStatus::Ready, None),
    ] {
        let fx = Fixture::new();
        fx.note(rel, NOTE);
        fx.insert(rel);
        fx.drain(&fx.gws("gws-lost", BANNER), NOW);
        // The earlier insert of this note was not chosen, and still counts.
        let mut row = fx.insert(rel);
        row.status = status;
        row.last_error = error.map(ToString::to_string);
        write_record(fx.work(), &row).unwrap();
        let before = fx.bytes(&row.id);

        let outcome = fx
            .drain_ids(&fx.gws("gws", CREATED), LATER, &[&row.id])
            .unwrap();
        assert_eq!(
            (outcome.drained, outcome.blocked, outcome.failed),
            (0, 1, 0),
            "{status:?}"
        );
        assert!(!outcome.sign_in_required, "{status:?}");
        let reason = outcome.reason_of(&row.id).unwrap();
        assert!(reason.starts_with("insert_waits"), "{status:?}: {reason}");
        assert!(reason.contains(rel), "{status:?}: {reason}");
        assert_eq!(fx.calls("insert"), 1, "{status:?}");
        assert_eq!(fx.bytes(&row.id), before, "{status:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_chosen_request_keeps_its_record_when_its_line_cannot_be_removed() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let rel = "tasks/active/task.md";
    fx.note(rel, NOTE);
    let id = fx.insert(rel).id;
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    fx.set(rel, "googleTaskId", Some("g-1"));
    let before = fx.bytes(&id);
    let dir = fx.work().join("tasks/active");
    let gws = fx.gws("gws", CREATED);

    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
    let outcome = fx.drain_ids(&gws, LATER, &[&id]).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!((outcome.blocked, outcome.unconfirmed), (1, 1));
    let reason = outcome.reason_of(&id).unwrap();
    assert!(reason.contains("from tasks/active/task.md"), "{reason}");
    assert_eq!(fx.bytes(&id), before);
}

#[test]
fn an_insert_that_an_older_version_could_not_save_is_never_sent_again() {
    let error = format!("{PROVIDER_LOCAL_COMMIT_FAILED} the note changed");
    let rel = "tasks/active/task.md";
    for status in [
        OutboxStatus::Ready,
        OutboxStatus::RetryNeeded,
        OutboxStatus::AuthBlocked,
    ] {
        let fx = Fixture::new();
        let gws = fx.gws("gws", CREATED);
        let row = fx.row(rel, status, Some(&error));
        let before = fx.bytes(&row.id);

        let chosen = fx.drain_ids(&gws, LATER, &[&row.id]).unwrap();
        assert_eq!((chosen.blocked, chosen.unconfirmed), (1, 1), "{status:?}");
        assert_eq!(chosen.reason_of(&row.id), Some(&error), "{status:?}");
        assert_eq!(fx.bytes(&row.id), before, "{status:?}");

        fx.drain(&gws, LATER);
        let held = fx.record(&row.id);
        assert_eq!(held.status, OutboxStatus::AuthBlocked, "{status:?}");
        assert_eq!(held.last_error.as_deref(), Some(error.as_str()));
        let refused = task_integrations_retry(fx.work_path(), None, NOW.into()).unwrap_err();
        assert!(refused.contains("reconciliation"), "{status:?}: {refused}");

        // A later insert of the same note waits for it.
        let second = fx.insert(rel);
        assert_eq!(fx.drain(&gws, LATER).drained, 0, "{status:?}");
        fs::remove_file(record_path(fx.work(), &second.id)).unwrap();

        fx.set(rel, "googleTaskId", Some("g-1"));
        fx.set(rel, "googleTaskInsert", Some(&row.id));
        assert_eq!(fx.drain(&gws, LATER).drained, 1, "{status:?}");
        assert_eq!(fx.record(&row.id).status, OutboxStatus::Synced);
        assert_eq!(fx.calls(""), 0, "{status:?}");
    }
}

#[test]
fn a_run_with_ids_leaves_interrupted_requests_of_others_alone() {
    let fx = Fixture::new();
    let gws = fx.gws("gws", CREATED_EACH);
    let chosen = fx.row("tasks/active/chosen.md", OutboxStatus::Ready, None);
    let syncing = fx.row("tasks/active/syncing.md", OutboxStatus::Syncing, None);
    let mut prepared = fx.row("tasks/active/prepared.md", OutboxStatus::Prepared, None);
    prepared.op = OutboxOp::Complete;
    prepared.google_task_id = "g-1".into();
    write_record(fx.work(), &prepared).unwrap();
    let before = (fx.bytes(&syncing.id), fx.bytes(&prepared.id));

    fx.drain_ids(&gws, LATER, &[]).unwrap();
    let outcome = fx.drain_ids(&gws, LATER, &[&chosen.id]).unwrap();
    assert_eq!(outcome.drained, 1);
    assert_eq!((fx.bytes(&syncing.id), fx.bytes(&prepared.id)), before);

    // A run without IDs recovers both, as before.
    fx.drain(&gws, LATER);
    assert_eq!(fx.record(&syncing.id).status, OutboxStatus::Synced);
    assert!(!record_path(fx.work(), &prepared.id).exists());
}

#[test]
fn the_run_carries_the_reason_of_a_chosen_request_that_failed() {
    let fx = Fixture::new();
    let mut row = fx.row("tasks/active/task.md", OutboxStatus::Ready, None);
    row.google_task_id = "g-1".into();
    write_record(fx.work(), &row).unwrap();
    fx.set(&row.task_path, "googleTaskId", Some("g-1"));
    let gws = fx.gws(
        "gws",
        "echo '{\"error\":{\"code\":503,\"message\":\"Backend Error\"}}'; exit 1\n",
    );

    let outcome = fx.drain_ids(&gws, LATER, &[&row.id]).unwrap();
    assert_eq!((outcome.failed, outcome.blocked), (1, 0));
    assert_eq!(
        outcome.reason_of(&row.id),
        fx.record(&row.id).last_error.as_ref()
    );
}

#[test]
fn an_outbox_that_cannot_be_read_is_not_an_empty_one() {
    let fx = Fixture::new();
    assert!(stored_requests(fx.work_path()).unwrap().is_empty());
    let dir = outbox_dir_for(fx.work());
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    fs::write(&dir, "not a folder").unwrap();
    let error = stored_requests(fx.work_path()).unwrap_err();
    assert!(error.contains("outbox"), "{error}");
    // A run does not take it for an empty one either.
    let gws = fx.gws("gws", CREATED);
    let error = fx.drain_ids(&gws, LATER, &["ob-1"]).unwrap_err();
    assert!(error.contains("Cannot read the outbox"), "{error}");
    assert_eq!(fx.calls(""), 0);
}

#[test]
fn every_outbox_file_that_cannot_be_read_is_named_beside_the_others() {
    let fx = Fixture::new();
    let row = fx.row("tasks/active/one.md", OutboxStatus::Ready, None);
    let dir = outbox_dir_for(fx.work());
    fs::write(dir.join("ob-broken.json"), "{ not json").unwrap();
    fs::write(dir.join("ob-binary.json"), [0xff, 0xfe]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("no-such-file", dir.join("ob-link.json")).unwrap();
    // Not a request.
    fs::write(dir.join(".ob-1.json.maru-tmp-x"), "{").unwrap();

    let shown =
        tauri::async_runtime::block_on(ipc::read_task_integrations(fx.work_path())).unwrap();
    let ids: Vec<_> = shown.records.iter().map(|record| &record.id).collect();
    assert_eq!(ids, [&row.id]);
    let named: Vec<_> = shown
        .unreadable
        .iter()
        .map(|entry| {
            (
                Path::new(&entry.file).file_name().unwrap(),
                !entry.reason.is_empty(),
            )
        })
        .collect();
    let mut expected = vec!["ob-binary.json", "ob-broken.json"];
    if cfg!(unix) {
        expected.push("ob-link.json");
    }
    let expected: Vec<_> = (expected.iter())
        .map(|name| (std::ffi::OsStr::new(*name), true))
        .collect();
    assert_eq!(named, expected);
    // One that a sync removed after the folder was listed is no failure.
    let gone = records_in(vec![dir.join("ob-gone.json")]);
    assert_eq!(gone, OutboxListing::default());
}

#[test]
fn a_chosen_request_that_cannot_be_read_is_not_reported_as_finished() {
    let fx = Fixture::new();
    let dir = outbox_dir_for(fx.work());
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("ob-broken.json"), "{ not json").unwrap();
    fs::write(dir.join("ob-other.json"), "{ not json").unwrap();
    let ids = ["ob-broken".to_string()];
    let run = drain_counting(fx.work_path(), NOW.into(), None, Some(&ids[..]), |_| true).unwrap();
    let [row] = &run.unfinished[..] else {
        panic!("only the chosen request: {run:?}");
    };
    assert_eq!((&row.id, row.state), (&ids[0], UnfinishedState::NotSent));
    // The answer names the real folder; the temporary one can be behind a link.
    let file = dir.canonicalize().unwrap().join("ob-broken.json");
    assert_eq!(Path::new(&row.rel_path), file);
    assert!(row.reason.contains("cannot be read"), "{}", row.reason);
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

#[test]
fn a_chosen_insert_with_an_id_in_its_note_does_not_wait_for_its_next_try() {
    let fx = Fixture::new();
    let gws = fx.gws("gws", CREATED);
    let rel = "tasks/active/task.md";
    let error = format!("{PROVIDER_LOCAL_COMMIT_FAILED} the note changed");
    let mut row = fx.row(rel, OutboxStatus::RetryNeeded, Some(&error));
    row.next_retry_at = Some(HOUR_LATER.into());
    write_record(fx.work(), &row).unwrap();
    fx.set(rel, "googleTaskId", Some("g-1"));
    fx.set(rel, "googleTaskInsert", Some(&row.id));
    let before = fx.bytes(&row.id);

    // A run without IDs keeps the backoff.
    assert_eq!(fx.drain(&gws, NOW).drained, 0);
    assert_eq!(fx.bytes(&row.id), before);

    let chosen = fx.drain_ids(&gws, NOW, &[&row.id]).unwrap();
    assert_eq!((chosen.drained, chosen.blocked), (1, 0));
    assert_eq!(fx.record(&row.id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls(""), 0);
}

#[test]
fn an_error_that_ends_a_run_also_names_the_requests_that_ended_before_it() {
    let fx = Fixture::new();
    let reason = format!("{PROVIDER_OUTCOME_UNKNOWN}: the line was cut");
    let held = fx.row(
        "tasks/active/held.md",
        OutboxStatus::AuthBlocked,
        Some(&reason),
    );
    let mut broken = fx.row("tasks/active/broken.md", OutboxStatus::Ready, None);
    let gws = fx.relinked_during_the_call(&mut broken);

    let error = fx
        .drain_ids(&gws, LATER, &[&held.id, &broken.id])
        .unwrap_err();
    assert!(
        error.contains(&format!("\nheld: tasks/active/held.md: {reason}")),
        "{error}"
    );
    assert!(!error.starts_with('\n'), "{error}");
}

fn states(outcome: &DrainOutcome) -> Vec<(&str, UnfinishedState)> {
    let rows = outcome.unfinished.iter();
    rows.map(|row| (row.id.as_str(), row.state)).collect()
}

#[test]
fn a_stopped_run_has_an_entry_for_every_request_it_left_behind() {
    let fx = Fixture::new();
    let mut rows = ["a", "b", "c"].map(|name| {
        fx.row(
            &format!("tasks/active/{name}.md"),
            OutboxStatus::Ready,
            None,
        )
    });
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let [sent, broken, later] = &mut rows;
    // The call of the first one damages the saved second one.
    let gws = fx.gws(
        "gws-damage",
        &format!(
            "echo x > '{}'\n{CREATED}",
            record_path(fx.work(), &broken.id).display()
        ),
    );
    let before = fx.bytes(&later.id);

    let outcome = fx.report(&gws, &[sent, broken, later]);
    let error = outcome.error.clone().unwrap();
    assert_eq!((outcome.drained, outcome.failed), (1, 1));
    assert_eq!(
        states(&outcome),
        [
            (broken.id.as_str(), UnfinishedState::Failed),
            (later.id.as_str(), UnfinishedState::NotSent),
        ]
    );
    assert_eq!(outcome.reason_of(&broken.id), Some(&error));
    let reason = outcome.reason_of(&later.id).unwrap();
    assert!(reason.contains(&broken.task_path), "{reason}");
    assert!(reason.contains(&error), "{reason}");
    assert_eq!(fx.bytes(&later.id), before);
    // The text form for the other callers does not repeat them.
    assert_eq!(outcome.named_in(error.clone()), error);
}

#[test]
fn a_run_without_gws_says_so_for_each_request_that_needs_it() {
    let fx = Fixture::new();
    let error = format!("{PROVIDER_OUTCOME_UNKNOWN}: the line was cut");
    let blocked = OutboxStatus::AuthBlocked;
    let held = fx.row("tasks/active/held.md", blocked, Some(&error));
    let ready = fx.row("tasks/active/ready.md", OutboxStatus::Ready, None);
    let failed = fx.row(
        "tasks/active/failed.md",
        OutboxStatus::RetryNeeded,
        Some("503"),
    );
    let before = [&held, &ready, &failed].map(|row| fx.bytes(&row.id));

    let missing = fx.work().join("no-gws").to_string_lossy().into_owned();
    let outcome = fx.report(&missing, &[&held, &ready, &failed]);
    let stopped = outcome.error.clone().unwrap();
    assert!(stopped.starts_with("cli_missing"), "{stopped}");
    assert_eq!(outcome.reason_of(&held.id), Some(&error));
    for row in [&ready, &failed] {
        assert_eq!(outcome.reason_of(&row.id), Some(&stopped));
    }
    assert_eq!(outcome.unfinished.len(), 3);
    assert_eq!((outcome.blocked, outcome.sign_in_required), (1, false));
    assert_eq!(
        [&held, &ready, &failed].map(|row| fx.bytes(&row.id)),
        before
    );
}

/// The file is there and executable, but the system cannot run it.
#[cfg(unix)]
#[test]
fn a_gws_that_does_not_start_leaves_every_request_and_note_as_before() {
    let fx = Fixture::new();
    // Its note gets the answer below, so it ends without a call.
    let done = fx.row("tasks/active/done.md", OutboxStatus::Ready, None);
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    // Google refused this one before, so its note has the line already.
    let again = fx.row("tasks/active/again.md", OutboxStatus::Ready, None);
    fx.drain(&fx.gws("gws-429", &gws_failure_script(429, "Quota")), NOW);
    assert_eq!(fx.record(&again.id).status, OutboxStatus::RetryNeeded);
    // The person put the value in quotes, which means the same.
    let again_path = fx.work().join("tasks/active/again.md");
    let line = |value: &str| format!("googleTaskInsert: {value}\n");
    let quoted = fs::read_to_string(&again_path)
        .unwrap()
        .replace(&line(&again.id), &line(&format!("'{}'", again.id)));
    assert!(
        quoted.contains(&line(&format!("'{}'", again.id))),
        "{quoted}"
    );
    fs::write(&again_path, quoted).unwrap();
    let first = fx.row("tasks/active/first.md", OutboxStatus::Ready, None);
    // A note without a header must not keep an empty one.
    fx.note("tasks/active/first.md", "# Ship it\n");
    fx.set("tasks/active/done.md", "googleTaskId", Some("g-1"));
    task_integrations_retry(fx.work_path(), Some(vec![done.id.clone()]), LATER.into()).unwrap();
    let waiting = [&first, &again];
    let paths = ["tasks/active/first.md", "tasks/active/again.md"];
    let read = |rel: &str| fs::read_to_string(fx.work().join(rel)).unwrap();
    let before = (waiting.map(|row| fx.bytes(&row.id)), paths.map(read));

    let gws = fx.work().join("gws-broken");
    crate::test_support::write_executable_fixture(&gws, "#!/no/such/interpreter\n", 0o755).unwrap();
    let gws = gws.to_string_lossy().into_owned();
    // Alone, each row is the one that finds out that gws does not start.
    for chosen in [&[&first][..], &[&again], &[&first, &again, &done]] {
        let outcome = fx.report(&gws, chosen);
        let stopped = outcome.error.clone().unwrap();
        assert!(stopped.starts_with("cli_missing: "), "{stopped}");
        for part in [gws.as_str(), "gws path", "--gws", "PATH"] {
            assert!(stopped.contains(part), "{part}: {stopped}");
        }
        for row in waiting {
            let selected = chosen.iter().any(|one| one.id == row.id);
            let reason = selected.then_some(&stopped);
            assert_eq!(outcome.reason_of(&row.id), reason);
        }
        assert_eq!((outcome.failed, outcome.blocked), (0, 0));
        assert_eq!(
            (waiting.map(|row| fx.bytes(&row.id)), paths.map(read)),
            before
        );
    }
    assert_eq!(fx.record(&done.id).status, OutboxStatus::Synced);
}

#[test]
fn a_recovered_request_keeps_the_time_of_the_run_that_left_it() {
    let fx = Fixture::new();
    let row = fx.row("tasks/active/cut.md", OutboxStatus::Syncing, None);

    let missing = fx.work().join("no-gws").to_string_lossy().into_owned();
    let outcome = fx.report(&missing, &[&row]);
    assert_eq!(
        states(&outcome),
        [(row.id.as_str(), UnfinishedState::NotSent)]
    );
    // The panel takes a later time for the change of another sync.
    let stored = fx.record(&row.id);
    assert_eq!(
        (stored.status, stored.updated_at.as_str()),
        (OutboxStatus::Ready, LATER)
    );
}

#[test]
fn a_failed_recovery_still_answers_for_every_request() {
    let fx = Fixture::new();
    let gws = fx.gws("gws", CREATED);
    let unknown = format!("{PROVIDER_OUTCOME_UNKNOWN}: the app was closed");
    let sent = fx.row(
        "tasks/active/sent.md",
        OutboxStatus::Syncing,
        Some(&unknown),
    );
    let ready = fx.row("tasks/active/ready.md", OutboxStatus::Ready, None);
    // The last row by ID; its file has another name, so it cannot be dropped.
    let mut lost = fx.row("tasks/active/lost.md", OutboxStatus::Prepared, None);
    let file = record_path(fx.work(), &lost.id);
    lost.id = "zz-lost".into();
    lost.op = OutboxOp::Complete;
    fs::write(&file, serde_json::to_string(&lost).unwrap()).unwrap();

    let outcome = fx.report(&gws, &[&sent, &ready, &lost]);
    let error = outcome.error.clone().unwrap();
    assert!(error.starts_with("Cannot drop prepared"), "{error}");
    let mut left = states(&outcome);
    left.sort_by_key(|(id, _)| *id);
    let mut all = [&sent, &ready, &lost].map(|row| (row.id.as_str(), UnfinishedState::NotSent));
    all.sort_by_key(|(id, _)| *id);
    assert_eq!(left, all);
    // The first row was saved before the failure and may be in Google.
    let stored = fx.record(&sent.id);
    assert_eq!(
        (stored.status, stored.updated_at.as_str()),
        (OutboxStatus::AuthBlocked, LATER)
    );
    assert_eq!(outcome.reason_of(&sent.id), Some(&unknown));
    for row in [&ready, &lost] {
        let reason = outcome.reason_of(&row.id).unwrap();
        assert!(reason.contains(&error), "{reason}");
        assert!(reason.contains("send this request again"), "{reason}");
    }
    assert_eq!(fx.calls(""), 0);
    // The other callers get the error as before.
    assert_eq!(fx.drain_ids(&gws, LATER, &[&ready.id]).unwrap().drained, 1);
    let all = task_integrations_drain(fx.work_path(), LATER.into(), Some(gws)).unwrap_err();
    assert_eq!(all, error);
}

#[test]
fn a_sign_in_problem_is_named_by_the_request_that_met_it() {
    let fx = Fixture::new();
    let error = format!("{PROVIDER_OUTCOME_UNKNOWN}: 401 is in this note");
    let blocked = OutboxStatus::AuthBlocked;
    let held = fx.row("tasks/active/401.md", blocked, Some(&error));
    let mut row = fx.row("tasks/active/task.md", OutboxStatus::Ready, None);
    row.google_task_id = "g-1".into();
    write_record(fx.work(), &row).unwrap();
    fx.set(&row.task_path, "googleTaskId", Some("g-1"));
    let gws = fx.gws(
        "gws",
        "echo 'Using keyring backend: keyring' >&2; echo '{\"error\":{\"code\":401}}'; exit 1\n",
    );

    let outcome = fx.report(&gws, &[&held, &row]);
    assert!(outcome.sign_in_required && outcome.error.is_none());
    for entry in &outcome.unfinished {
        // Maru holds the first; Google answered the second.
        let sent = entry.id == row.id;
        let state = if sent {
            UnfinishedState::Failed
        } else {
            UnfinishedState::Held
        };
        assert_eq!((entry.state, entry.sign_in_required), (state, sent));
    }
    assert_eq!(outcome.unfinished.len(), 2);
}

#[test]
fn a_chosen_request_that_another_sync_is_sending_says_so() {
    let fx = Fixture::new();
    let gws = fx.gws("gws", CREATED);
    let owned = fx.row("tasks/active/owned.md", OutboxStatus::Syncing, None);
    let before = fx.bytes(&owned.id);
    let flight = OutboxFlight(Arc::new(()));
    let key = record_path(fx.work(), &owned.id).canonicalize().unwrap();
    ACTIVE_OUTBOX
        .lock()
        .unwrap()
        .push((key, Arc::downgrade(&flight.0)));

    let outcome = fx.report(&gws, &[&owned]);
    assert_eq!(
        states(&outcome),
        [(owned.id.as_str(), UnfinishedState::NotSent)]
    );
    assert_eq!(outcome.unfinished[0].reason, OTHER_SYNC);
    assert_eq!(
        (outcome.drained, outcome.failed, outcome.blocked),
        (0, 0, 0)
    );
    assert_eq!((fx.calls("insert"), fx.bytes(&owned.id)), (0, before));

    // When that sync is gone, its interrupted request is one to send again.
    drop(flight);
    assert_eq!(fx.report(&gws, &[&owned]).drained, 1);
}

/// Give a row the first or the last place of the run.
fn placed(fx: &Fixture, row: &mut OutboxRecord, first: bool) {
    fs::remove_file(record_path(fx.work(), &row.id)).unwrap();
    let place = if first { "00000000" } else { "ffffffff" };
    row.id = format!("{}-{place}", row.id.split_once('-').unwrap().0);
    write_record(fx.work(), row).unwrap();
}

#[test]
fn a_request_that_its_note_ends_does_not_wait_when_the_run_stops() {
    for first in [true, false] {
        let fx = Fixture::new();
        let mut stops = fx.row("tasks/active/stops.md", OutboxStatus::Ready, None);
        placed(&fx, &mut stops, first);
        let gws = fx.relinked_during_the_call(&mut stops);
        // The task is open again, so Google must not complete it.
        let mut open = fx.row("tasks/active/open.md", OutboxStatus::Ready, None);
        fx.set(&open.task_path, "googleTaskId", Some("g-9"));
        open.op = OutboxOp::Complete;
        open.google_task_id = "g-9".into();
        placed(&fx, &mut open, !first);
        let outcome = fx.run(&gws, NOW);
        assert!(outcome.error.is_some());
        assert_eq!(fx.record(&open.id).status, OutboxStatus::Synced);
        assert_eq!(fx.calls("g-9"), 0);
    }
}

#[test]
fn a_held_request_is_not_written_again_for_the_same_reason() {
    let fx = Fixture::new();
    let row = fx.row("tasks/active/task.md", OutboxStatus::Ready, None);
    fs::write(record_path(fx.work(), "damaged"), "{").unwrap();
    let missing = fx.work().join("no-gws").display().to_string();
    fx.run(&missing, NOW);
    let held = fx.bytes(&row.id);
    let reason = fx.record(&row.id).last_error.unwrap();
    assert!(reason.contains("damaged.json"), "{reason}");
    for gws in [missing, fx.gws("gws", CREATED)] {
        let outcome = fx.run(&gws, NEXT_DAY);
        assert_eq!(fx.bytes(&row.id), held);
        assert_eq!(outcome.reason_of(&row.id), Some(&reason));
    }
    assert_eq!(fx.calls("insert"), 0);
}

/// The first row writes its ID into the note, which answers the second one.
#[test]
fn a_run_without_gws_judges_a_request_by_the_notes_as_they_are_now() {
    let fx = Fixture::new();
    let rel = "tasks/active/task.md";
    let mut made = fx.row(rel, OutboxStatus::RetryNeeded, Some("write_back_failed: x"));
    made.google_task_id = "g-1".into();
    made.link_pending = Some(true);
    write_record(fx.work(), &made).unwrap();
    fx.note(rel, &fx.with_line(&made, ""));
    let next = fx.insert(rel);
    let missing = fx.work().join("no-gws").display().to_string();
    let outcome = fx.run(&missing, LATER);
    assert_eq!(fx.record(&made.id).status, OutboxStatus::Synced);
    let next = fx.record(&next.id);
    assert_eq!((next.status, next.attempts), (OutboxStatus::Ready, 0));
    let reason = outcome.reason_of(&next.id).unwrap();
    assert!(reason.contains("no-gws"), "{reason}");
}

#[test]
fn an_unconfirmed_insert_names_a_damaged_outbox_file_as_long_as_it_is_there() {
    let fx = Fixture::new();
    let row = fx.row("tasks/active/task.md", OutboxStatus::Ready, None);
    let gws = fx.gws("gws-lost", BANNER);
    fx.drain(&gws, NOW);
    // The person wrote the ID, which another insert could have got.
    fx.set(&row.task_path, "googleTaskId", Some("g-7"));
    let damaged = record_path(fx.work(), "damaged");
    fs::write(&damaged, "{").unwrap();
    fx.drain(&gws, LATER);
    let named = fx.record(&row.id);
    let reason = named.last_error.as_deref().unwrap();
    assert!(send_gate::insert_unconfirmed(&named), "{reason}");
    assert_eq!(reason.matches("damaged.json").count(), 1, "{reason}");
    let bytes = fx.bytes(&row.id);
    fx.drain(&gws, NEXT_DAY);
    assert_eq!(fx.bytes(&row.id), bytes);
    fs::remove_file(damaged).unwrap();
    fx.drain(&gws, NEXT_DAY);
    assert_eq!(fx.record(&row.id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("insert"), 1);
}

#[cfg(unix)]
#[test]
fn a_request_that_is_too_large_for_gws_does_not_stop_the_others() {
    let fx = Fixture::new();
    let rel = "tasks/active/large.md";
    let mut large = fx.row(rel, OutboxStatus::Ready, None);
    let title = "x".repeat(2 << 20);
    large.payload.as_mut().unwrap().title = title.clone();
    placed(&fx, &mut large, true);
    fx.note(rel, &NOTE.replace("Ship it", &title));
    let mut other = fx.row("tasks/active/other.md", OutboxStatus::Ready, None);
    placed(&fx, &mut other, false);
    let gws = fx.gws("gws", CREATED_EACH);
    let outcome = fx.run(&gws, NOW);
    assert_eq!(fx.record(&other.id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("insert"), 1);
    let held = fx.record(&large.id);
    assert_eq!(held.status, OutboxStatus::RetryNeeded);
    assert!(!send_gate::insert_unconfirmed(&held));
    // gws never started, so nothing was tried and no later time is set.
    assert_eq!((held.attempts, &held.next_retry_at), (0, &None));
    let reason = held.last_error.unwrap();
    assert!(reason.contains(rel) && reason.contains("Shorten the title"));
    assert!(reason.len() < 1000, "{}", reason.len());
    assert_eq!(outcome.reason_of(&large.id), Some(&reason));

    // The step that the reason names is enough.
    let note = fs::read_to_string(fx.work().join(rel)).unwrap();
    fx.note(rel, &note.replace(&title, "Short"));
    fx.drain(&gws, NEXT_DAY);
    let sent = fx.record(&large.id);
    let reason = sent.last_error.unwrap_or_default();
    assert_eq!(sent.status, OutboxStatus::Synced, "{reason:.600}");
    assert_eq!(fx.calls("Short"), 1);
}

#[cfg(unix)]
#[test]
fn a_request_that_is_too_large_keeps_its_reason_when_the_outbox_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let rel = "tasks/active/large.md";
    let mut large = fx.row(rel, OutboxStatus::Ready, None);
    let title = "x".repeat(2 << 20);
    large.payload.as_mut().unwrap().title = title.clone();
    placed(&fx, &mut large, true);
    fx.note(rel, &NOTE.replace("Ship it", &title));
    let outbox = outbox_dir_for(fx.work());
    let set = |folder: &Path, mode| {
        fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
    };
    let outcome = {
        let outbox = outbox.clone();
        let _hook = crate::atomic_file::PathTransactionTestHook::new(
            fx.work().canonicalize().unwrap(),
            "provider-return:task_integrations_drain",
            move || set(&outbox, 0o500),
        );
        fx.run(&fx.gws("gws", CREATED_EACH), NOW)
    };
    set(&outbox, 0o700);
    let reason = outcome.reason_of(&large.id).unwrap();
    for part in [
        "nothing was sent",
        "Shorten the title",
        "could not save this state",
    ] {
        assert!(reason.contains(part), "{reason:.900}");
    }
}

#[cfg(unix)]
#[test]
fn a_gws_that_does_not_start_is_no_attempt_when_the_line_stays_in_the_note() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let row = fx.row("tasks/active/task.md", OutboxStatus::Ready, None);
    let before = fx.record(&row.id);
    let gws = fx.work().join("gws-broken");
    crate::test_support::write_executable_fixture(&gws, "#!/no/such/interpreter\n", 0o755).unwrap();
    let folder = fx.work().join("tasks/active");
    let set = |folder: &Path, mode| {
        fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
    };
    let outcome = {
        let folder = folder.clone();
        let _hook = crate::atomic_file::PathTransactionTestHook::new(
            fx.work().canonicalize().unwrap(),
            "provider-return:task_integrations_drain",
            move || set(&folder, 0o500),
        );
        fx.run(&gws.to_string_lossy(), LATER)
    };
    set(&folder, 0o700);
    assert!(fs::read_to_string(fx.work().join(&row.task_path))
        .unwrap()
        .contains(&row.id));
    // The line can hold a later request for this note, so the reason names it.
    let reason = outcome.reason_of(&row.id).unwrap();
    for part in [
        "cli_missing: ",
        "Maru cannot remove the line",
        "the next Retry then",
        &row.task_path,
    ] {
        assert!(reason.contains(part), "{reason}");
    }
    assert!(outcome.error.unwrap().starts_with("cli_missing: "));
    let after = fx.record(&row.id);
    assert_eq!(
        (
            after.status,
            after.attempts,
            &after.sent_from,
            &after.last_error
        ),
        (
            before.status,
            before.attempts,
            &before.sent_from,
            &before.last_error
        )
    );
    fx.drain(&fx.gws("gws", CREATED), LATER);
    assert_eq!(fx.record(&row.id).status, OutboxStatus::Synced);
}

#[cfg(unix)]
#[test]
fn a_held_request_that_cannot_be_saved_keeps_its_reason() {
    use std::os::unix::fs::PermissionsExt;
    for has_gws in [true, false] {
        let fx = Fixture::new();
        let row = fx.row("tasks/active/task.md", OutboxStatus::Ready, None);
        fs::write(record_path(fx.work(), "damaged"), "{").unwrap();
        let gws = if has_gws {
            fx.gws("gws", CREATED)
        } else {
            fx.work().join("no-gws").display().to_string()
        };
        let outbox = outbox_dir_for(fx.work());
        let set = |mode| fs::set_permissions(&outbox, fs::Permissions::from_mode(mode)).unwrap();
        set(0o500);
        let outcome = fx.run(&gws, LATER);
        set(0o700);
        let reason = outcome.reason_of(&row.id).unwrap();
        for part in ["damaged.json", "could not save this state", "permissions"] {
            assert!(reason.contains(part), "{has_gws} {part}: {reason}");
        }
        assert_eq!(fx.calls(""), 0);
    }
}
