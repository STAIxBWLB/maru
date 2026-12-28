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

    fn rename(&self, from: &str, to: &str) {
        let to = self.work().join(to);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::rename(self.work().join(from), to).unwrap();
    }

    fn set(&self, rel: &str, key: &str, value: Option<&str>) {
        let path = self.work().join(rel);
        let raw = fs::read_to_string(&path).unwrap();
        let value = value.map(|value| FrontmatterValue::String(value.to_string()));
        fs::write(&path, update_frontmatter_content(&raw, key, value).unwrap()).unwrap();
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

        let refused =
            task_integrations_retry(fx.work_path(), Some(vec![id]), NOW.into()).unwrap_err();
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
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    // The note moves to another bucket while the call runs.
    let moving = format!(
        "cd '{}' && mkdir -p tasks/done && mv tasks/active/task.md tasks/done/task.md\n{CREATED}",
        fx.work().display()
    );
    let gws = fx.gws("gws-move", &moving);
    assert!(task_integrations_drain(fx.work_path(), NOW.into(), Some(gws)).is_err());
    let first = fx.record(&id);
    assert_eq!(first.google_task_id, "g-new");
    assert_eq!(first.link_pending, Some(true));
    // A failed follow-up update replaces the stored error, not the evidence.
    task_integrations_retry(fx.work_path(), None, NOW.into()).unwrap();
    fx.drain(
        &fx.gws("gws-500", &gws_failure_script(500, "Backend Error")),
        LATER,
    );

    fx.insert("tasks/done/task.md");
    fx.drain(&fx.gws("gws", CREATED), LATER);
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

const LINE: &str = "googleTaskInsert: ";

#[test]
fn the_note_carries_the_request_until_its_result_is_known() {
    for (name, body, left) in [
        ("created", CREATED.to_string(), false),
        ("refused", gws_failure_script(429, "Quota"), false),
        ("dropped", gws_failure_script(404, "List not found"), false),
        ("unknown", BANNER.to_string(), true),
    ] {
        let fx = Fixture::new();
        fx.note("tasks/active/task.md", NOTE);
        let id = fx.insert("tasks/active/task.md").id;
        let note = fx.work().join("tasks/active/task.md");
        let seen = fx.work().join("seen");
        let gws = fx.gws(
            "gws",
            &format!(
                "cat '{}' > '{}'\n{}",
                note.display(),
                seen.display(),
                body.trim_start_matches("#!/bin/sh\n")
            ),
        );
        fx.drain(&gws, NOW);
        let during = fs::read_to_string(seen).unwrap();
        assert!(during.contains(LINE) && during.contains(&id), "{name}");
        let after = fs::read_to_string(note).unwrap();
        assert_eq!(after.contains(LINE), left, "{name}: {after}");
        assert_eq!(after.contains("googleTaskId: g-new"), name == "created");
        assert!(after.ends_with("# Ship it\n"), "{name}: {after}");
    }
}

#[test]
fn a_note_moved_or_renamed_by_hand_gets_no_second_insert() {
    for (moved, old_path_reused) in [
        ("tasks/done/focus.md", true),
        ("tasks/active/another-name.md", false),
    ] {
        let fx = Fixture::new();
        fx.note("tasks/active/focus.md", NOTE);
        fx.insert("tasks/active/focus.md");
        fx.drain(&fx.gws("gws", BANNER), NOW);
        fx.rename("tasks/active/focus.md", moved);

        let second = fx.insert(moved).id;
        let ok = fx.gws("gws-ok", CREATED);
        if old_path_reused {
            fx.note("tasks/active/focus.md", NOTE);
        }
        fx.drain(&ok, NOW);
        assert_eq!(fx.calls("insert"), 1, "{moved}");
        let waiting = fx.record(&second);
        assert_eq!(waiting.status, OutboxStatus::RetryNeeded, "{moved}");
        let reason = waiting.last_error.unwrap();
        assert!(reason.contains(LINE), "{reason}");
        if old_path_reused {
            // The new note at the old path is another item.
            fx.insert("tasks/active/focus.md");
            assert_eq!(fx.drain(&ok, NOW).drained, 1);
            assert_eq!(fx.calls("insert"), 2);
        }
    }
}

#[test]
fn an_id_in_the_moved_note_ends_the_request_next_to_a_note_of_the_same_name() {
    for moved in ["tasks/done/focus-2.md", "tasks/done/focus-2.MD"] {
        let fx = Fixture::new();
        fx.note("tasks/active/focus.md", NOTE);
        fx.note("tasks/done/focus.md", NOTE);
        let id = fx.insert("tasks/active/focus.md").id;
        let gws = fx.gws("gws", BANNER);
        fx.drain(&gws, NOW);
        fx.rename("tasks/active/focus.md", moved);
        fx.set(moved, "googleTaskId", Some("g-found"));

        assert_eq!(fx.drain(&gws, NOW).drained, 1, "{moved}");
        assert_eq!(fx.record(&id).status, OutboxStatus::Synced, "{moved}");
        assert_eq!(fx.calls("tasks"), 1, "{moved}");
        let note = fs::read_to_string(fx.work().join(moved)).unwrap();
        assert!(!note.contains(LINE), "{note}");
    }
}

#[test]
fn the_id_google_no_longer_has_does_not_end_the_insert_that_replaces_it() {
    let fx = Fixture::new();
    fx.note(
        "tasks/active/task.md",
        "---\nstatus: active\ngoogleTaskId: g-old\n---\n# Ship it\n",
    );
    let mut update = fx.insert("tasks/active/task.md");
    update.google_task_id = "g-old".into();
    write_record(fx.work(), &update).unwrap();
    // With the keyring line every failure is held until the person retries it.
    let gone = gws_failure_script(404, "Not Found").replace("Using keyring backend: keyring\n", "");
    fx.drain(&fx.gws("gws-404", &gone), NOW);
    let note = fs::read_to_string(fx.work().join("tasks/active/task.md")).unwrap();
    assert!(!note.contains("g-old"), "{note}");

    let lost = fx.gws("gws-lost", BANNER);
    assert_eq!(fx.drain(&lost, LATER).unconfirmed, 1);
    let ok = fx.gws("gws-ok", CREATED);
    assert_eq!(fx.drain(&ok, LATER).drained, 0);
    assert_eq!(fx.record(&update.id).status, OutboxStatus::AuthBlocked);
    assert_eq!(fx.calls("insert"), 1);
}

#[test]
fn a_request_without_a_line_in_any_note_is_held_by_its_file_name() {
    let fx = Fixture::new();
    fx.note("tasks/active/focus.md", NOTE);
    let id = fx.insert("tasks/active/focus.md").id;
    fx.drain(&fx.gws("gws", BANNER), NOW);
    // As left by an older version: no line, and the old path is taken again.
    fx.note("tasks/active/focus.md", NOTE);
    fx.note("tasks/done/focus.md", NOTE);
    let ok = fx.gws("gws-ok", CREATED);
    fx.insert("tasks/active/focus.md");
    fx.insert("tasks/done/focus.md");
    fx.drain(&ok, NOW);
    assert_eq!(fx.calls("insert"), 1);

    // The line in one note names the request again, so its ID ends it.
    let message = fx.record(&id).last_error.unwrap();
    assert!(message.contains(&format!("{LINE}{id}")), "{message}");
    fx.set("tasks/done/focus.md", "googleTaskInsert", Some(&id));
    fx.set("tasks/done/focus.md", "googleTaskId", Some("g-found"));
    fx.drain(&ok, LATER);
    assert_eq!(fx.record(&id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("insert"), 2, "only the other note is sent");
}

#[test]
fn a_copied_note_waits_until_the_person_removes_the_line() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    fx.insert("tasks/active/task.md");
    fx.drain(&fx.gws("gws", BANNER), NOW);
    fs::copy(
        fx.work().join("tasks/active/task.md"),
        fx.work().join("tasks/active/copy.md"),
    )
    .unwrap();
    fx.set("tasks/active/task.md", "googleTaskId", Some("g-found"));
    let ok = fx.gws("gws-ok", CREATED);
    fx.drain(&ok, NOW);

    let copy = fx.insert("tasks/active/copy.md").id;
    fx.drain(&ok, NOW);
    assert_eq!(fx.calls("insert"), 1);
    let reason = fx.record(&copy).last_error.unwrap();
    assert!(reason.contains("delete"), "{reason}");
    fx.set("tasks/active/copy.md", "googleTaskInsert", None);
    fx.drain(&ok, LATER);
    assert_eq!(fx.record(&copy).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("insert"), 2);
}

#[test]
fn nothing_is_sent_when_the_note_cannot_carry_the_request() {
    let fx = Fixture::new();
    let ok = fx.gws("gws", CREATED);
    let id = fx.insert("tasks/active/task.md").id;
    let check = |now: &str, called: usize| {
        fx.drain(&ok, now);
        assert_eq!(fx.calls("insert"), called);
        fx.record(&id)
    };
    let missing = check(NOW, 0);
    assert_eq!(missing.status, OutboxStatus::RetryNeeded);
    assert!(missing.last_error.unwrap().contains("tasks/active/task.md"));

    fx.note(
        "tasks/active/task.md",
        "---\nstatus: [active\n---\n# Ship it\n",
    );
    let malformed = check(LATER, 0);
    assert!(malformed
        .last_error
        .unwrap()
        .contains("tasks/active/task.md"));

    fx.note("tasks/active/task.md", NOTE);
    let sent = check("2026-07-21T18:00:00+09:00", 1);
    assert_eq!(sent.status, OutboxStatus::Synced);
}

#[test]
fn an_unreadable_outbox_record_holds_inserts_and_names_its_file() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    fs::write(outbox_dir_for(fx.work()).join("broken.json"), "{").unwrap();
    fx.drain(&fx.gws("gws", CREATED), NOW);
    assert_eq!(fx.calls("insert"), 0);
    let reason = fx.record(&id).last_error.unwrap();
    assert!(reason.contains("broken.json"), "{reason}");
}

#[cfg(unix)]
#[test]
fn a_reply_maru_could_not_read_is_unknown_because_gws_had_started() {
    let child = std::process::Command::new("true").spawn().unwrap();
    // Someone else takes the exit status, so waiting for it fails.
    // SAFETY: the pid is our own child, and a null status is allowed.
    unsafe { libc::waitpid(child.id() as i32, std::ptr::null_mut(), 0) };
    let lost = send_gate::collect(child);
    assert!(matches!(
        insert_outcome(&lost),
        InsertOutcome::Unknown(text) if text.contains("could not read its result")
    ));
}

#[test]
fn a_lost_reply_holds_the_note_even_when_an_editor_dropped_the_line() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    // An open editor saves its older text while the call runs.
    let saved = format!(
        "printf '%s' '{NOTE}' > '{}'\n{BANNER}",
        fx.work().join("tasks/active/task.md").display()
    );
    fx.drain(&fx.gws("gws-lost", &saved), NOW);
    assert_eq!(
        fs::read_to_string(fx.work().join("tasks/active/task.md")).unwrap(),
        NOTE
    );
    assert_eq!(fx.record(&id).status, OutboxStatus::AuthBlocked);

    let gws = fx.gws("gws", CREATED);
    let next = fx.insert("tasks/active/task.md").id;
    fx.drain(&gws, LATER);
    // Moving the note does not lose the older record either.
    fx.rename("tasks/active/task.md", "tasks/done/task.md");
    fx.insert("tasks/done/task.md");
    fx.drain(&gws, LATER);
    assert_eq!(fx.calls("insert"), 1);
    assert_ne!(fx.record(&next).status, OutboxStatus::Synced);
}

#[test]
fn an_answered_insert_loses_its_line_wherever_its_note_is() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    // Another folder: the record names only the old path.
    fx.rename("tasks/active/task.md", "calendar/task-2.md");
    fx.set("calendar/task-2.md", "googleTaskId", Some("g-1"));

    fx.drain(&fx.gws("gws", CREATED), LATER);
    assert_eq!(fx.record(&id).status, OutboxStatus::Synced);
    let raw = fs::read_to_string(fx.work().join("calendar/task-2.md")).unwrap();
    assert!(!raw.contains(&id), "{raw}");
}

#[cfg(unix)]
#[test]
fn a_line_that_cannot_be_removed_keeps_the_request_and_names_the_note() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    fx.set("tasks/active/task.md", "googleTaskId", Some("g-1"));
    let dir = fx.work().join("tasks/active");
    let gws = fx.gws("gws", CREATED);

    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
    let outcome = fx.drain(&gws, LATER);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!((outcome.blocked, outcome.drained), (1, 0));
    let held = fx.record(&id);
    assert!(send_gate::insert_unconfirmed(&held));
    let message = held.last_error.unwrap();
    assert!(message.contains("from tasks/active/task.md"), "{message}");

    // The next sync ends it. Nothing was sent again.
    assert_eq!(fx.drain(&gws, LATER).drained, 1);
    assert_eq!(fx.record(&id).status, OutboxStatus::Synced);
    assert_eq!(fx.calls("insert"), 1);
}

#[test]
fn a_new_item_google_refuses_for_good_counts_as_failed() {
    // Without the keyring banner, which still holds every request (#790).
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    fx.insert("tasks/active/task.md");
    let outcome = fx.drain(
        &fx.gws(
            "gws",
            "echo '{\"error\":{\"code\":404,\"message\":\"tasklist not found\"}}'; exit 1\n",
        ),
        NOW,
    );
    assert_eq!((outcome.failed, outcome.drained), (1, 0));
    assert_eq!(outcome.refused.len(), 1);
    assert_eq!(outcome.refused[0].rel_path, "tasks/active/task.md");
    assert!(outcome.refused[0].reason.contains("tasklist not found"));
    assert!(list_records(fx.work()).unwrap().is_empty());
    let raw = fs::read_to_string(fx.work().join("tasks/active/task.md")).unwrap();
    assert!(!raw.contains("googleTaskInsert"), "{raw}");
}

#[test]
fn a_new_id_is_not_written_into_another_note_at_the_old_path() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    // While Google answers, the note moves and another takes its path.
    let body = format!(
        "cd '{}' && mv tasks/active/task.md tasks/active/task-2.md && printf -- '---\\nstatus: active\\n---\\n# Other\\n' > tasks/active/task.md\n{CREATED}",
        fx.work().display()
    );
    let outcome = fx.drain(&fx.gws("gws", &body), NOW);
    assert_eq!(outcome.failed, 1);
    let read = |rel: &str| fs::read_to_string(fx.work().join(rel)).unwrap();
    assert!(!read("tasks/active/task.md").contains("g-new"));
    let held = fx.record(&id);
    assert_eq!(held.google_task_id, "g-new");
    let message = held.last_error.unwrap();
    assert!(message.contains("tasks/active/task-2.md"), "{message}");
    assert!(message.contains("g-new"), "{message}");

    fx.set("tasks/active/task-2.md", "googleTaskId", Some("g-new"));
    fx.drain(&fx.gws("gws-ok", CREATED), LATER);
    assert_eq!(fx.record(&id).status, OutboxStatus::Synced);
    assert!(!read("tasks/active/task-2.md").contains(&id));
    assert!(!read("tasks/active/task.md").contains("g-new"));
    assert_eq!(fx.calls("tasks insert"), 1);
}

#[test]
fn a_new_id_is_not_written_into_a_note_that_waits_for_another_insert() {
    for kept in [true, false] {
        let fx = Fixture::new();
        fx.note("tasks/active/task.md", NOTE);
        let id = fx.insert("tasks/active/task.md").id;
        let away = if kept {
            "mv tasks/active/task.md tasks/active/task-2.md"
        } else {
            "rm tasks/active/task.md"
        };
        let body = format!(
            "cd '{}' && {away} && printf -- '---\\nstatus: active\\ngoogleTaskInsert: other-request\\n---\\n# Other\\n' > tasks/active/task.md\n{CREATED}",
            fx.work().display()
        );
        let outcome = fx.drain(&fx.gws("gws", &body), NOW);
        assert_eq!(outcome.failed, 1, "kept: {kept}");
        let raw = fs::read_to_string(fx.work().join("tasks/active/task.md")).unwrap();
        assert!(!raw.contains("g-new"), "kept: {kept}: {raw}");
        let held = fx.record(&id);
        assert_eq!(held.google_task_id, "g-new");
        let message = held.last_error.unwrap();
        assert!(message.contains("note_moved"), "kept: {kept}: {message}");
    }
}

#[test]
fn a_refusal_is_reported_although_the_note_changed_during_the_call() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    let body = format!(
        "sed -i.bak 's/status: active/status: waiting/' '{}'\n{}",
        fx.work().join("tasks/active/task.md").display(),
        gws_failure_script(400, "Invalid Value").trim_start_matches("#!/bin/sh\n")
    );
    let outcome = fx.drain(&fx.gws("gws", &body), NOW);
    assert_eq!((outcome.blocked, outcome.unconfirmed), (1, 0));
    let held = fx.record(&id);
    assert!(!send_gate::insert_unconfirmed(&held));
    let reason = held.last_error.unwrap();
    assert!(reason.contains("Invalid Value"), "{reason}");
    let raw = fs::read_to_string(fx.work().join("tasks/active/task.md")).unwrap();
    assert!(raw.contains("status: waiting"), "{raw}");
    assert!(!raw.contains("googleTaskInsert"), "{raw}");
}

#[cfg(unix)]
#[test]
fn a_refusal_keeps_googles_answer_when_its_line_cannot_be_removed() {
    use std::os::unix::fs::PermissionsExt;
    // The folder name meets the text rule for a sign-in problem.
    let rel = "tasks/oauth/task.md";
    for (banner, code, message) in [
        (true, 403, "Quota exceeded"),
        (false, 403, "Quota exceeded"),
        (false, 404, "Not Found"),
    ] {
        let label = format!("banner {banner}, {code}");
        let fx = Fixture::new();
        fx.note(rel, NOTE);
        let id = fx.insert(rel).id;
        let dir = fx.work().join("tasks/oauth");
        let mut answer = gws_failure_script(code, message);
        if !banner {
            answer = answer.replace("Using keyring backend: keyring\n", "");
        }
        let body = format!(
            "chmod 500 '{}'\n{}",
            dir.display(),
            answer.trim_start_matches("#!/bin/sh\n")
        );
        let outcome = fx.drain(&fx.gws("gws", &body), NOW);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(outcome.failed + outcome.blocked, 1, "{label}");
        assert!(!outcome.sign_in_required, "{label}");
        let kept = fx.record(&id);
        assert!(!send_gate::insert_unconfirmed(&kept), "{label}");
        let text = kept.last_error.unwrap();
        assert!(text.contains(message), "{label}: {text}");
        assert!(text.contains(&format!("from {rel}")), "{label}: {text}");
    }
}

#[cfg(unix)]
#[test]
fn a_refusal_whose_note_cannot_be_read_keeps_the_request_until_it_can() {
    use std::os::unix::fs::PermissionsExt;
    let rel = "tasks/active/task.md";
    // A copy that can be read does not stand in for the note itself.
    for copied in [false, true] {
        let fx = Fixture::new();
        fx.note(rel, NOTE);
        let id = fx.insert(rel).id;
        let note = fx.work().join(rel);
        let copy = fx.work().join("tasks/active/copy.md");
        let body = format!(
            "{}chmod 000 '{}'\n{}",
            if copied {
                format!("cp '{}' '{}'\n", note.display(), copy.display())
            } else {
                String::new()
            },
            note.display(),
            gws_failure_script(404, "Not Found").trim_start_matches("#!/bin/sh\n")
        );
        fx.drain(&fx.gws("gws", &body), NOW);
        fs::set_permissions(&note, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(fs::read_to_string(&note).unwrap().contains(&id));
        let kept = fx.record(&id);
        assert!(!send_gate::insert_unconfirmed(&kept));
        let text = kept.last_error.unwrap();
        assert!(text.contains("Not Found"), "{copied}: {text}");
        assert!(
            text.contains(&format!("cannot read {rel}")),
            "{copied}: {text}"
        );

        // The next sync removes the line, and the note can send again.
        let _ = fs::remove_file(&copy);
        task_integrations_retry(fx.work_path(), None, LATER.into()).unwrap();
        fx.drain(&fx.gws("gws-ok", CREATED), LATER);
        let raw = fs::read_to_string(&note).unwrap();
        assert!(!raw.contains("googleTaskInsert"), "{copied}: {raw}");
    }
}

#[test]
fn a_note_in_the_folder_of_another_request_ends_its_own() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    // Only the second request makes `projects/` a folder Maru looks in.
    fx.note("projects/other.md", NOTE);
    let other = fx.insert("projects/other.md").id;
    fx.rename("tasks/active/task.md", "projects/task.md");
    fx.set("projects/task.md", "googleTaskId", Some("g-1"));

    fx.drain(&fx.gws("gws", CREATED), LATER);
    assert_eq!(fx.record(&id).status, OutboxStatus::Synced);
    assert_eq!(fx.record(&other).status, OutboxStatus::Synced);
    let raw = fs::read_to_string(fx.work().join("projects/task.md")).unwrap();
    assert!(!raw.contains("googleTaskInsert"), "{raw}");
}

#[test]
fn a_request_its_note_has_answered_ends_without_gws() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    fx.set("tasks/active/task.md", "googleTaskId", Some("g-1"));

    let missing = fx.work().join("no-gws").to_string_lossy().into_owned();
    let drained =
        task_integrations_drain(fx.work_path(), LATER.into(), Some(missing.clone())).unwrap();
    assert_eq!((drained.drained, drained.blocked), (1, 0));
    assert_eq!(fx.record(&id).status, OutboxStatus::Synced);

    // With a request to send next to it, the missing gws is still reported.
    fx.note("tasks/active/next.md", NOTE);
    fx.insert("tasks/active/next.md");
    task_integrations_drain(fx.work_path(), LATER.into(), Some(missing)).unwrap_err();
}

#[test]
fn an_unknown_result_is_reported_although_the_note_changed_during_the_call() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    let body = format!(
        "sed -i.bak 's/status: active/status: waiting/' '{}'\n{BANNER}",
        fx.work().join("tasks/active/task.md").display(),
    );
    let outcome = fx.drain(&fx.gws("gws", &body), NOW);
    assert_eq!((outcome.blocked, outcome.unconfirmed), (1, 1));
    assert_eq!(outcome.unfinished.len(), 1);
    let held = fx.record(&id);
    assert_eq!(held.status, OutboxStatus::AuthBlocked);
    assert!(send_gate::insert_unconfirmed(&held));
    let raw = fs::read_to_string(fx.work().join("tasks/active/task.md")).unwrap();
    assert!(
        raw.contains("status: waiting") && raw.contains(&id),
        "{raw}"
    );
}

#[test]
fn a_requeued_request_its_note_has_answered_ends_without_gws() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    fx.set("tasks/active/task.md", "googleTaskId", Some("g-1"));
    task_integrations_retry(fx.work_path(), None, LATER.into()).unwrap();
    assert_eq!(fx.record(&id).status, OutboxStatus::Ready);

    // One row must be sent and one is answered, in whichever order they come.
    fx.note("tasks/active/next.md", NOTE);
    let next = fx.insert("tasks/active/next.md");
    let missing = fx.work().join("no-gws").to_string_lossy().into_owned();
    let error = task_integrations_drain(fx.work_path(), LATER.into(), Some(missing)).unwrap_err();
    assert!(error.starts_with("cli_missing"), "{error}");
    assert_eq!(fx.record(&id).status, OutboxStatus::Synced);

    // The row that needs gws is as it was, so it is due as soon as gws is back.
    assert_eq!(
        record_revision(&fx.record(&next.id)),
        record_revision(&next)
    );
    let raw = fs::read_to_string(fx.work().join("tasks/active/next.md")).unwrap();
    assert_eq!(raw, NOTE);
}

#[test]
fn an_unknown_result_does_not_stop_the_retry_of_the_others() {
    let fx = Fixture::new();
    for rel in ["tasks/active/held.md", "tasks/active/answered.md"] {
        fx.note(rel, NOTE);
    }
    let held = fx.insert("tasks/active/held.md").id;
    let answered = fx.insert("tasks/active/answered.md").id;
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    fx.note("tasks/active/next.md", NOTE);
    let mut next = fx.insert("tasks/active/next.md");
    next.status = OutboxStatus::RetryNeeded;
    write_record(fx.work(), &next).unwrap();
    fx.set("tasks/active/answered.md", "googleTaskId", Some("g-1"));
    let before = record_revision(&fx.record(&held));
    // A completion left behind by a crash has an unknown result too.
    let mut crashed = fx.insert("tasks/active/crashed.md");
    crashed.op = OutboxOp::Complete;
    crashed.google_task_id = "g-9".into();
    crashed.payload = None;
    crashed.status = OutboxStatus::AuthBlocked;
    crashed.last_error = Some(format!("{PROVIDER_OUTCOME_UNKNOWN}: interrupted"));
    write_record(fx.work(), &crashed).unwrap();

    let retried = task_integrations_retry(fx.work_path(), None, LATER.into()).unwrap();
    assert_eq!(retried.requeued, 2);
    assert_eq!(record_revision(&fx.record(&held)), before);
    // A person who picks the held one still gets the refusal.
    let refused = task_integrations_retry(fx.work_path(), Some(vec![held.clone()]), LATER.into());
    assert!(refused
        .unwrap_err()
        .starts_with("provider_outcome_requires_reconciliation"));

    fx.drain(&fx.gws("gws", CREATED), LATER);
    assert_eq!(fx.calls("patch"), 0);
    assert_eq!(fx.record(&crashed.id).status, OutboxStatus::AuthBlocked);
    // It has an ID, so a person can pick it and send it again.
    let picked = Some(vec![crashed.id.clone()]);
    let retried = task_integrations_retry(fx.work_path(), picked, LATER.into()).unwrap();
    assert_eq!(retried.requeued, 1);
    assert_eq!(fx.calls("insert"), 3, "two unknown results and the new one");
    assert_eq!(fx.record(&answered).status, OutboxStatus::Synced);
    assert_eq!(fx.record(&next.id).status, OutboxStatus::Synced);
    assert_eq!(fx.record(&held).status, OutboxStatus::AuthBlocked);
}

#[test]
fn a_row_held_while_gws_is_missing_is_named_in_the_error() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    fx.insert("tasks/active/task.md");
    fx.drain(&fx.gws("gws-lost", BANNER), NOW);
    // The second insert of the same note waits for the first; the other must be sent.
    let waiting = fx.insert("tasks/active/task.md");
    fx.note("tasks/active/next.md", NOTE);
    fx.insert("tasks/active/next.md");

    let missing = fx.work().join("no-gws").to_string_lossy().into_owned();
    let error = task_integrations_drain(fx.work_path(), LATER.into(), Some(missing)).unwrap_err();
    assert!(error.starts_with("cli_missing"), "{error}");
    let reason = fx.record(&waiting.id).last_error.unwrap();
    assert!(
        error.contains(&format!("failed: tasks/active/task.md: {reason}")),
        "{error}"
    );
}

#[test]
fn a_request_waits_with_a_reason_when_the_send_lock_cannot_be_opened() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let record = fx.insert("tasks/active/task.md");
    let lock = outbox_dir_for(fx.work()).join("send.lock");
    fs::create_dir(&lock).unwrap();

    let outcome = fx.drain(&fx.gws("gws", CREATED), NOW);
    assert_eq!((outcome.failed, fx.calls("insert")), (1, 0));
    let raw = fs::read_to_string(fx.work().join("tasks/active/task.md")).unwrap();
    assert_eq!(raw, NOTE);
    let waiting = fx.record(&record.id);
    assert_eq!(waiting.status, OutboxStatus::RetryNeeded);
    assert!(waiting.last_error.unwrap().contains("send.lock"));
}

#[cfg(unix)]
#[test]
fn a_workspace_that_allows_no_new_files_gets_no_send_lock() {
    let home = crate::atomic_file::phase08_06::Home::new();
    let mut fx = Fixture::new();
    fx.tmp = tempfile::tempdir_in(home.root.path()).unwrap();
    fx.calls = fx.work().join("calls.log");
    fs::create_dir_all(fx.work().join(".maru")).unwrap();
    fx.note("tasks/active/task.md", NOTE);
    let record = fx.insert("tasks/active/task.md");
    let mut left = fx.insert("tasks/active/left.md");
    left.status = OutboxStatus::Syncing;
    write_record(fx.work(), &left).unwrap();
    let gws = fx.gws("gws", CREATED);
    // Nextcloud permissions: 1 read + 2 change, without 4 create.
    let registry = crate::vault_list::workspace_registry_path().unwrap();
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let set_role = |role: &str| {
        let entry = json!({"label": "Fixture", "path": fx.work_path(), "visibility": "private",
            "provider": "nextcloud", "writePolicy": "direct",
            "permissionSummary": {"role": role, "source": "manual"}});
        fs::write(&registry, json!({"workspaces": [entry]}).to_string()).unwrap();
    };
    set_role("3");
    let lock = outbox_dir_for(fx.work()).join("send.lock");

    // Recovery needs no lock file: without one, no process is sending.
    assert_eq!(recover_outbox(fx.work()).unwrap().recovered, 1);
    assert!(!lock.exists());
    fs::remove_file(record_path(fx.work(), &left.id)).unwrap();

    // A failed row says why it was not sent, also after "Refresh all".
    let mut failed = fx.record(&record.id);
    failed.status = OutboxStatus::RetryNeeded;
    write_record(fx.work(), &failed).unwrap();
    task_integrations_retry(fx.work_path(), None, NOW.into()).unwrap();
    assert_eq!(fx.drain(&gws, NOW).failed, 1);
    assert!(!lock.exists());
    assert_eq!(fx.calls("insert"), 0);
    let raw = fs::read_to_string(fx.work().join("tasks/active/task.md")).unwrap();
    assert_eq!(raw, NOTE);
    let waiting = fx.record(&record.id);
    assert_eq!(waiting.status, OutboxStatus::RetryNeeded);
    let reason = waiting.last_error.unwrap();
    assert!(
        reason.contains("send.lock") && reason.contains("Allow new files"),
        "{reason}"
    );

    // With the file in place, changing it is enough.
    fs::write(&lock, "").unwrap();
    assert_eq!(fx.drain(&gws, LATER).drained, 1);
    assert_eq!(fx.calls("insert"), 1);
}

#[test]
fn the_send_lock_cannot_be_moved_or_replaced() {
    let fx = Fixture::new();
    let outbox = outbox_dir_for(fx.work());
    fs::create_dir_all(&outbox).unwrap();
    let lock = outbox.join("send.lock");
    let guard = |source: &Path, target: &Path| {
        crate::task_completion::guard_managed_task_move(fx.work(), source, target)
    };
    let elsewhere = fx.work().join("elsewhere");
    guard(&outbox, &elsewhere).unwrap();

    fs::write(&lock, "").unwrap();
    for source in [&lock, &outbox, &today_dir(fx.work())] {
        assert!(guard(source, &elsewhere).is_err(), "{}", source.display());
    }
    assert!(guard(&elsewhere, &lock).is_err());
    guard(&outbox.join("other.json"), &elsewhere).unwrap();

    // The folder can be a link to another one in the workspace.
    #[cfg(unix)]
    {
        let real = fx.work().join("real");
        fs::rename(&outbox, &real).unwrap();
        std::os::unix::fs::symlink(&real, &outbox).unwrap();
        for source in [&real.join("send.lock"), &real, &lock, &outbox] {
            assert!(guard(source, &elsewhere).is_err(), "{}", source.display());
        }
        guard(&real.join("other.json"), &elsewhere).unwrap();
    }
}

#[test]
fn a_401_asks_for_a_sign_in_although_the_held_record_cannot_be_read_again() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let id = fx.insert("tasks/active/task.md").id;
    let work = normalize_existing_dir(&fx.work_path()).unwrap();
    let path = record_path(&work, &id);
    let _hook = crate::atomic_file::PathTransactionTestHook::new(
        work,
        "recorded:task_integrations_drain",
        move || fs::write(&path, "{").unwrap(),
    );
    let outcome = fx.drain(
        &fx.gws("gws", &gws_failure_script(401, "Invalid Credentials")),
        NOW,
    );
    assert_eq!(outcome.blocked, 1);
    assert!(outcome.sign_in_required);
    assert_eq!(outcome.unfinished.len(), 1);
    assert!(outcome.unfinished[0].1.reason.contains("401"));
}

#[test]
fn a_request_another_process_is_sending_is_not_interrupted() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let mut record = fx.insert("tasks/active/task.md");
    record.status = OutboxStatus::Syncing;
    write_record(fx.work(), &record).unwrap();
    // A handle of its own stands for the other process.
    let other = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(outbox_dir_for(fx.work()).join("send.lock"))
        .unwrap();
    other.lock_shared().unwrap();
    let gws = fx.gws("gws", CREATED);

    fx.drain(&gws, NOW);
    assert_eq!(fx.record(&record.id).status, OutboxStatus::Syncing);
    assert_eq!(fx.calls("insert"), 0);

    // The other process ended without an answer: now the request is interrupted.
    drop(other);
    assert_eq!(recover_outbox(fx.work()).unwrap().recovered, 1);
}

#[test]
fn a_request_holds_the_send_lock_while_gws_runs() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    fx.insert("tasks/active/task.md");
    let work = normalize_existing_dir(&fx.work_path()).unwrap();
    let lock = outbox_dir_for(&work).join("send.lock");
    let held = Arc::new(Mutex::new(Vec::new()));
    let seen = held.clone();
    let probe = lock.clone();
    let _hook = crate::atomic_file::PathTransactionTestHook::new(
        work,
        "provider-return:task_integrations_drain",
        move || {
            let file = fs::File::open(&probe).unwrap();
            seen.lock().unwrap().push(file.try_lock().is_err());
        },
    );
    fx.drain(&fx.gws("gws", CREATED), NOW);
    assert_eq!(*held.lock().unwrap(), [true]);
    fs::File::open(&lock).unwrap().try_lock().unwrap();
}

#[test]
fn a_failed_request_has_a_reason_although_gws_printed_nothing() {
    let retry = OutboxStatus::RetryNeeded;
    for (name, body, text, status) in [
        ("exit", "exit 1\n", "without any output", retry),
        ("signal", "kill -9 $$\n", "without any output", retry),
        // The banner still holds the request for the person.
        (
            "banner",
            BANNER,
            "exit status: 1",
            OutboxStatus::AuthBlocked,
        ),
    ] {
        let fx = Fixture::new();
        fx.note("tasks/active/task.md", NOTE);
        fx.set("tasks/active/task.md", "googleTaskId", Some("g-1"));
        let mut record = fx.insert("tasks/active/task.md");
        record.google_task_id = "g-1".into();
        write_record(fx.work(), &record).unwrap();

        let outcome = fx.drain(&fx.gws("gws", body), NOW);
        assert_eq!(fx.calls("patch"), 1, "{name}");
        assert_eq!(outcome.failed + outcome.blocked, 1, "{name}");
        let reason = &outcome.unfinished[0].1.reason;
        assert!(reason.contains(text), "{name}: {reason}");
        assert!(reason.contains("Run gws in a terminal"), "{name}: {reason}");
        let stored = fx.record(&record.id);
        assert_eq!(stored.status, status, "{name}");
        assert_eq!(stored.last_error.as_ref(), Some(reason), "{name}");
    }
}
