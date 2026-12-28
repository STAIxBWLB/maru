//! Inserts whose result is unknown, or whose new ID is not in the note yet (#788).

use super::tests::gws_failure_script;
use super::*;

const NOW: &str = "2026-07-21T09:00:00+09:00";
const LATER: &str = "2026-07-21T12:00:00+09:00";
const NOTE: &str = "---\nstatus: active\n---\n# Ship it\n";

struct Fixture {
    tmp: tempfile::TempDir,
    calls: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join(".maru")).unwrap();
        let calls = tmp.path().join("calls.log");
        Self { tmp, calls }
    }

    fn work(&self) -> &Path {
        self.tmp.path()
    }

    fn work_path(&self) -> String {
        self.work().to_string_lossy().into_owned()
    }

    fn note(&self, rel: &str, raw: &str) {
        let path = self.work().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, raw).unwrap();
    }

    fn insert(&self, rel: &str) -> OutboxRecord {
        enqueue_record(
            self.work(),
            OutboxRecordDraft {
                op: OutboxOp::Upsert,
                task_path: rel.to_string(),
                google_task_id: String::new(),
                google_task_list_id: Some("list-7".to_string()),
                payload: Some(UpsertPayload {
                    title: "Ship it".to_string(),
                    notes: format!("File: {rel}"),
                    due: None,
                }),
                status: OutboxStatus::Ready,
                web_action_id: None,
                calendar_id: None,
                calendar: None,
            },
            NOW,
        )
        .unwrap()
    }

    /// A gws that logs its arguments on one line and then runs `body`.
    fn gws(&self, name: &str, body: &str) -> String {
        let bin = self.work().join(name);
        let body = body.trim_start_matches("#!/bin/sh\n");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\n{body}",
            self.calls.display()
        );
        crate::test_support::write_executable_fixture(&bin, script, 0o755).unwrap();
        bin.to_string_lossy().into_owned()
    }

    fn drain(&self, gws: &str, now: &str) -> DrainOutcome {
        task_integrations_drain(self.work_path(), now.to_string(), Some(gws.to_string())).unwrap()
    }

    fn calls(&self, needle: &str) -> usize {
        fs::read_to_string(&self.calls)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains(needle))
            .count()
    }

    fn record(&self, id: &str) -> OutboxRecord {
        read_record(self.work(), id).unwrap()
    }
}

const BANNER: &str = "echo 'Using keyring backend: keyring' >&2; exit 1\n";
const CREATED: &str = "echo '{\"id\":\"g-new\"}'\n";

#[test]
fn an_insert_without_proof_of_its_result_is_sent_once() {
    for (name, body) in [
        ("banner", BANNER.to_string()),
        ("internal", gws_failure_script(500, "Backend Error")),
        ("timeout", gws_failure_script(408, "Request Timeout")),
        ("text", "echo 'network unreachable' >&2; exit 1\n".into()),
        ("other-exit", "echo 'invalid_grant' >&2; exit 2\n".into()),
        ("signal", "kill -9 $$\n".into()),
        ("empty", "exit 0\n".into()),
        ("blank-id", "echo '{\"id\":\"  \"}'\n".into()),
    ] {
        let fx = Fixture::new();
        fx.note("tasks/active/task.md", NOTE);
        let id = fx.insert("tasks/active/task.md").id;
        let gws = fx.gws("gws", &body);

        let first = fx.drain(&gws, NOW);
        assert_eq!((first.blocked, first.failed), (1, 0), "{name}");
        assert_eq!(first.unconfirmed, 1, "{name}");
        assert!(!first.sign_in_required, "{name}");
        let held = fx.record(&id);
        assert_eq!(held.status, OutboxStatus::AuthBlocked, "{name}");
        let message = held.last_error.unwrap();
        assert!(message.starts_with(PROVIDER_OUTCOME_UNKNOWN), "{name}");
        assert!(message.contains("googleTaskId"), "{name}: {message}");

        let refused = task_integrations_retry(fx.work_path(), None, NOW.into()).unwrap_err();
        assert!(
            refused.starts_with("provider_outcome_requires_reconciliation"),
            "{refused}"
        );
        fx.drain(&gws, LATER);
        assert_eq!(fx.calls("insert"), 1, "{name}");
    }
}

#[test]
fn an_insert_google_refused_can_be_sent_again() {
    for (name, body) in [
        ("sign-in", gws_failure_script(401, "Invalid Credentials")),
        ("quota", gws_failure_script(429, "Rate Limit Exceeded")),
        (
            "offline",
            gws_failure_script(500, "HTTP request failed: client error (Connect)"),
        ),
    ] {
        let fx = Fixture::new();
        fx.note("tasks/active/task.md", NOTE);
        let id = fx.insert("tasks/active/task.md").id;
        let first = fx.drain(&fx.gws("gws", &body), NOW);
        assert_eq!(first.unconfirmed, 0, "{name}");
        assert_eq!(first.sign_in_required, name == "sign-in", "{name}");
        task_integrations_retry(fx.work_path(), None, NOW.into()).unwrap();
        fx.drain(&fx.gws("gws-ok", CREATED), LATER);
        assert_eq!(fx.record(&id).status, OutboxStatus::Synced, "{name}");
        assert_eq!(fx.calls("insert"), 2, "{name}");
    }
}

#[test]
fn a_moved_note_gets_no_second_insert_while_the_first_is_unknown() {
    // A bucket move adds a number to a taken name, so two moves add two.
    for moved in [
        "tasks/done/focus-2.md",
        "tasks/done/focus-2-2.md",
        "tasks/done/focus-2-2-3.md",
    ] {
        let fx = Fixture::new();
        fx.note("tasks/active/focus-2.md", NOTE);
        fx.insert("tasks/active/focus-2.md");
        fx.drain(&fx.gws("gws", BANNER), NOW);
        fs::remove_file(fx.work().join("tasks/active/focus-2.md")).unwrap();
        fx.note(moved, NOTE);

        let second = fx.insert(moved).id;
        let ok = fx.gws("gws-ok", CREATED);
        fx.drain(&ok, NOW);
        assert_eq!(fx.calls("insert"), 1, "{moved}");
        let waiting = fx.record(&second);
        assert_eq!(waiting.status, OutboxStatus::RetryNeeded);
        let reason = waiting.last_error.unwrap();
        assert!(reason.contains("tasks/active/focus-2.md"), "{reason}");

        // The person writes the ID into the moved note: both records end.
        fx.note(
            moved,
            "---\nstatus: active\ngoogleTaskId: g-1\n---\n# Ship it\n",
        );
        fx.drain(&ok, LATER);
        assert_eq!(fx.calls("insert"), 1, "{moved}");
        assert!(list_records(fx.work())
            .unwrap()
            .iter()
            .all(|record| record.status == OutboxStatus::Synced));
    }
}

#[test]
fn an_unrelated_note_is_not_held() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    fx.note("tasks/active/task-2.md", NOTE);
    fx.insert("tasks/active/task.md");
    fx.drain(&fx.gws("gws", BANNER), NOW);
    fx.insert("tasks/active/task-2.md");
    assert_eq!(fx.drain(&fx.gws("gws-ok", CREATED), NOW).drained, 1);
    assert_eq!(fx.calls("insert"), 2);
}

#[test]
fn an_id_in_the_note_ends_an_unknown_insert_without_a_call() {
    for retry_first in [false, true] {
        let fx = Fixture::new();
        fx.note("tasks/active/task.md", NOTE);
        let id = fx.insert("tasks/active/task.md").id;
        let gws = fx.gws("gws", BANNER);
        fx.drain(&gws, NOW);
        fx.note(
            "tasks/active/task.md",
            "---\nstatus: active\ngoogleTaskId: g-found\n---\n# Ship it\n",
        );
        if retry_first {
            task_integrations_retry(fx.work_path(), None, NOW.into()).unwrap();
        }
        assert_eq!(fx.drain(&gws, NOW).drained, 1);
        let record = fx.record(&id);
        assert_eq!(record.status, OutboxStatus::Synced);
        assert_eq!(record.last_error, None);
        assert_eq!(fx.calls("tasks"), 1);
    }
}

#[test]
fn a_new_id_that_is_not_in_the_note_yet_holds_the_next_insert() {
    let fx = Fixture::new();
    // The note is gone when the ID comes back, then appears in another bucket.
    fx.insert("tasks/active/task.md");
    let ok = fx.gws("gws", CREATED);
    fx.drain(&ok, NOW);
    let first = &list_records(fx.work()).unwrap()[0];
    assert_eq!(first.google_task_id, "g-new");
    assert_eq!(first.status, OutboxStatus::RetryNeeded);
    // A failed follow-up update replaces the stored error, not the evidence.
    fx.drain(
        &fx.gws("gws-500", &gws_failure_script(500, "Backend Error")),
        LATER,
    );

    fx.note("tasks/done/task.md", NOTE);
    fx.insert("tasks/done/task.md");
    fx.drain(&ok, LATER);
    assert_eq!(fx.calls("insert"), 1);
}

#[test]
fn a_second_queued_insert_updates_the_item_the_first_one_created() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    fx.insert("tasks/active/task.md");
    fx.insert("tasks/active/task.md");
    let outcome = fx.drain(&fx.gws("gws", CREATED), NOW);
    assert_eq!(outcome.drained, 2);
    assert_eq!((fx.calls("insert"), fx.calls("patch")), (1, 1));
}

#[test]
fn an_unknown_insert_is_not_offered_the_task_list_repair() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let mut record = fx.insert("tasks/active/task.md");
    record.google_task_list_id = None;
    assert!(has_unusable_task_list_linkage(&record));
    record.last_error = Some(format!("{PROVIDER_OUTCOME_UNKNOWN} no reply"));
    assert!(!has_unusable_task_list_linkage(&record));
}
