use super::*;
use crate::atomic_file::phase08_06::Home;
use crate::today_outbox::recover_outbox;

const NOTE: &str = "tasks/active/task.md";
const ARCHIVE: &str = "tasks/archive/task.md";
const CONTENT: &str = "---\nstatus: active\n---\n# Test\n";
const LINKED: &str = "---\nstatus: done\ngoogleTaskId: fake\n---\n# Test\n";

fn interrupt(tmp: &tempfile::TempDir, stage: &'static str) {
    receipt_intent::STOP_AT.with(|stop| stop.set(Some(stage)));
    let result = apply(tmp);
    assert_eq!(result.stale, 1, "{result:?}");
    assert!(
        result.items[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("injected interruption"),
        "{result:?}"
    );
    receipt_intent::STOP_AT.with(|stop| assert_eq!(stop.get(), None));
}

fn assert_held(tmp: &tempfile::TempDir, path: &Path) {
    let outcome = apply(tmp);
    assert_eq!(
        (outcome.applied, outcome.skipped, outcome.stale),
        (0, 0, 1),
        "{outcome:?}"
    );
    let reason = outcome.items[0].reason.as_deref().unwrap();
    assert!(reason.contains(ID) && reason.contains("Review"), "{reason}");
    assert!(path.is_file());
}

/// The web writes the completion into the note, so a note that is done and in
/// the archive is what a valid receipt finds.
#[test]
fn a_receipt_for_a_note_already_in_the_archive_is_applied_once() {
    let _home = Home::new();
    for stage in [None, Some("archive"), Some("ledger")] {
        let (tmp, pending) = setup("complete", ARCHIVE, LINKED);
        if let Some(stage) = stage {
            interrupt(&tmp, stage);
        }
        let result = apply(&tmp);
        let counts = (result.applied, result.skipped, result.stale);
        let expected = if stage.is_some() {
            (0, 1, 0)
        } else {
            (1, 0, 0)
        };
        assert_eq!(counts, expected, "{stage:?} {result:?}");
        assert!(!pending.exists());
        assert_eq!(list_records(tmp.path()).unwrap().len(), 1, "{stage:?}");
        assert!(tmp.path().join(ARCHIVE).is_file());
    }
}

#[test]
fn replay_finishes_only_the_recorded_effect_even_after_redelivery() {
    let _home = Home::new();
    for (op, content, stage) in [
        ("upsert", CONTENT, "upsert"),
        ("upsert", CONTENT, "ledger"),
        ("complete", CONTENT, "archive"),
        ("complete", LINKED, "archive"),
        ("complete", CONTENT, "ledger"),
        ("complete", LINKED, "ledger"),
    ] {
        let (tmp, pending) = setup(op, NOTE, content);
        let work = tmp.path();
        let original = fs::read(&pending).unwrap();
        interrupt(&tmp, stage);
        let before = list_records(work).unwrap();
        assert_eq!(
            before.len(),
            usize::from(op == "upsert" || content == LINKED)
        );
        let final_path = work.join(if op == "upsert" { NOTE } else { ARCHIVE });
        let final_note = fs::read(&final_path).unwrap();
        if !before.is_empty() {
            let result = crate::today_outbox::task_integrations_drain(
                work_path(&tmp),
                NOW.into(),
                Some(work.join("no-provider").to_string_lossy().into_owned()),
            )
            .unwrap();
            assert_eq!((result.blocked, result.drained), (1, 0));
            assert_eq!(list_records(work).unwrap(), before);
        }
        let first = apply(&tmp);
        assert_eq!((first.applied, first.skipped), (0, 1), "{stage} {first:?}");
        for row in &before {
            assert!(!receipt_intent::pending(work, row).unwrap());
        }
        assert!(!pending.exists());
        assert_eq!(apply(&tmp), WebActionsOutcome::default());
        fs::write(&pending, &original).unwrap();
        assert_eq!(apply(&tmp).skipped, 1);
        assert_eq!(
            fs::read(applied_path_for(work, &pending).unwrap()).unwrap(),
            original
        );
        assert_eq!(
            fs::read_to_string(applied_ledger_path(work))
                .unwrap()
                .lines()
                .count(),
            1
        );
        assert_eq!(list_records(work).unwrap(), before);
        assert_eq!(fs::read(final_path).unwrap(), final_note);
        if op == "complete" {
            assert!(!work.join(NOTE).exists());
            assert_eq!(fs::read_dir(work.join("tasks/archive")).unwrap().count(), 1);
        }
    }
}

#[test]
fn returned_error_before_first_write_allows_exactly_one_retry() {
    use crate::atomic_file::{AtomicWriteTestFailure, PathTransactionTestHook};
    let _home = Home::new();
    for (op, content, fault) in [
        ("complete", CONTENT, "note"),
        ("complete", LINKED, "outbox"),
        ("upsert", CONTENT, "outbox"),
        ("upsert", CONTENT, "revision"),
    ] {
        let (tmp, pending) = setup(op, NOTE, content);
        let work = tmp.path().canonicalize().unwrap();
        let note = work.join(NOTE);
        let intent = applied_ledger_path(&work).with_file_name(format!("{ID}.json"));
        let outbox = work.join(".maru/today/outbox");
        {
            let _failure =
                (fault == "note").then(|| AtomicWriteTestFailure::new(note.clone(), "rename"));
            let changed = note.clone();
            let obstacle = outbox.clone();
            let _hook =
                PathTransactionTestHook::new(intent.clone(), "web-action:prepared", move || {
                    match fault {
                        "outbox" => fs::write(&obstacle, "blocked").unwrap(),
                        "revision" => fs::write(&changed, "other revision").unwrap(),
                        _ => (),
                    }
                });
            assert_held(&tmp, &pending);
        }
        match fault {
            "outbox" => fs::remove_file(outbox).unwrap(),
            "revision" => {
                assert_eq!(fs::read_to_string(&note).unwrap(), "other revision");
                fs::write(&note, content).unwrap();
            }
            _ => (),
        }
        assert_eq!(fs::read_to_string(&note).unwrap(), content);
        assert!(list_records(&work).unwrap().is_empty());
        assert!(!applied_ledger_path(&work).exists());
        assert!(!intent.exists(), "{op} {fault}");
        let retry = apply(&tmp);
        assert_eq!(retry.applied, 1, "{op} {fault} {retry:?}");
        assert_eq!(apply(&tmp), WebActionsOutcome::default());
        assert_eq!(
            list_records(&work).unwrap().len(),
            usize::from(op == "upsert" || content == LINKED)
        );
        assert_eq!(work.join(ARCHIVE).exists(), op == "complete");
        assert_eq!(
            fs::read_to_string(applied_ledger_path(&work))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }
}

#[test]
fn failed_first_write_never_deletes_replaced_evidence() {
    use crate::atomic_file::{AtomicWriteTestFailure, PathTransactionTestHook};
    let _home = Home::new();
    let (tmp, pending) = setup("complete", NOTE, CONTENT);
    let work = tmp.path().canonicalize().unwrap();
    let intent = applied_ledger_path(&work).with_file_name(format!("{ID}.json"));
    let replaced = intent.clone();
    let _hook = PathTransactionTestHook::new(intent.clone(), "web-action:prepared", move || {
        fs::write(&replaced, "changed evidence").unwrap()
    });
    let _failure = AtomicWriteTestFailure::new(work.join(NOTE), "rename");
    let outcome = apply(&tmp);
    assert_eq!(outcome.stale, 1);
    let reason = outcome.items[0].reason.as_deref().unwrap();
    assert!(
        reason.contains("Injected atomic rename failure"),
        "{reason}"
    );
    assert!(reason.contains("intent changed"), "{reason}");
    assert_eq!(fs::read_to_string(intent).unwrap(), "changed evidence");
    assert_held(&tmp, &pending);
    assert_eq!(fs::read_to_string(work.join(NOTE)).unwrap(), CONTENT);
}

#[test]
fn failed_note_write_after_prepared_outbox_keeps_the_evidence() {
    let _home = Home::new();
    let (tmp, pending) = setup("complete", NOTE, LINKED);
    let work = tmp.path().canonicalize().unwrap();
    {
        let _failure = crate::atomic_file::AtomicWriteTestFailure::new(work.join(NOTE), "rename");
        assert_held(&tmp, &pending);
    }
    let rows = list_records(&work).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, OutboxStatus::Prepared);
    assert!(applied_ledger_path(&work)
        .with_file_name(format!("{ID}.json"))
        .is_file());
    // A concurrent edit still prevents automatic cleanup on the next apply.
    fs::write(work.join(NOTE), "Edited after failure").unwrap();
    assert_held(&tmp, &pending);
    assert_eq!(list_records(&work).unwrap(), rows);
    assert_eq!(
        fs::read_to_string(work.join(NOTE)).unwrap(),
        "Edited after failure"
    );
}

fn assert_reapplied_once(tmp: &tempfile::TempDir, pending: &Path, old: &str) {
    let work = tmp.path();
    let original = fs::read(pending).unwrap();
    let retry = apply(tmp);
    assert_eq!(
        (retry.applied, retry.skipped, retry.stale),
        (1, 0, 0),
        "{retry:?}"
    );
    assert!(work.join(ARCHIVE).is_file());
    assert!(!work.join(NOTE).exists() && !pending.exists());
    let rows = list_records(work).unwrap();
    assert_eq!(rows.len(), 1);
    assert_ne!(rows[0].id, old);
    assert_eq!(rows[0].status, OutboxStatus::Ready);
    assert_eq!(rows[0].web_action_id.as_deref(), Some(ID));
    assert!(!receipt_intent::pending(work, &rows[0]).unwrap());
    fs::write(pending, original).unwrap();
    assert_eq!(apply(tmp).skipped, 1);
    assert_eq!(list_records(work).unwrap(), rows);
    assert_eq!(fs::read_dir(work.join("tasks/archive")).unwrap().count(), 1);
    assert_eq!(
        fs::read_to_string(applied_ledger_path(work))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[test]
fn linked_note_write_failure_retries_once_when_the_before_image_survives() {
    let _home = Home::new();
    let (tmp, pending) = setup("complete", NOTE, LINKED);
    let work = tmp.path().canonicalize().unwrap();
    {
        let _failure = crate::atomic_file::AtomicWriteTestFailure::new(work.join(NOTE), "rename");
        assert_held(&tmp, &pending);
    }
    let row = list_records(&work).unwrap().pop().unwrap();
    assert_eq!(row.status, OutboxStatus::Prepared);
    assert_eq!(fs::read_to_string(work.join(NOTE)).unwrap(), LINKED);
    recover_outbox(&work).unwrap();
    assert_reapplied_once(&tmp, &pending, &row.id);
}

// Literal pre-#772 persisted schema, without an intent or acknowledgement.
fn legacy_row(work: &Path, op: &str, status: &str) -> PathBuf {
    let file = work.join(".maru/today/outbox/legacy.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut row = serde_json::json!({
        "id":"legacy", "webActionId":ID, "taskPath":NOTE, "op":op,
        "status":status, "attempts":0, "createdAt":NOW, "updatedAt":NOW,
        "googleTaskId": if op == "complete" || status == "synced" { "fake" } else { "" },
    });
    if op == "upsert" {
        row["payload"] = serde_json::json!({"title":"Test","notes":format!("File: {NOTE}")});
    }
    fs::write(&file, row.to_string()).unwrap();
    file
}

#[test]
fn interruption_between_removals_converges_through_legacy_replay() {
    let _home = Home::new();
    let (tmp, pending) = setup("complete", NOTE, LINKED);
    let work = tmp.path().canonicalize().unwrap();
    {
        let _failure = crate::atomic_file::AtomicWriteTestFailure::new(work.join(NOTE), "rename");
        assert_held(&tmp, &pending);
    }
    let before = list_records(&work).unwrap();
    interrupt(&tmp, "discard-intent");
    assert_eq!(list_records(&work).unwrap(), before);
    assert!(!applied_ledger_path(&work)
        .with_file_name(format!("{ID}.json"))
        .exists());
    assert_reapplied_once(&tmp, &pending, &before[0].id);
}

#[test]
fn changed_prepared_row_never_authorizes_cleanup_or_retry() {
    let _home = Home::new();
    let (tmp, pending) = setup("complete", NOTE, LINKED);
    let work = tmp.path().canonicalize().unwrap();
    {
        let _failure = crate::atomic_file::AtomicWriteTestFailure::new(work.join(NOTE), "rename");
        assert_held(&tmp, &pending);
    }
    let intent = applied_ledger_path(&work).with_file_name(format!("{ID}.json"));
    let original = fs::read(&intent).unwrap();
    let mut row = list_records(&work).unwrap().pop().unwrap();
    row.google_task_id = "different".into();
    write_record(&work, &row).unwrap();
    let before = list_records(&work).unwrap();
    assert_held(&tmp, &pending);
    assert_eq!(fs::read(&intent).unwrap(), original);
    assert_eq!(list_records(&work).unwrap(), before);
    assert_eq!(fs::read_to_string(work.join(NOTE)).unwrap(), LINKED);
    assert!(!applied_ledger_path(&work).exists());
}

#[test]
fn linked_revision_change_before_publication_never_creates_a_prepared_row() {
    let _home = Home::new();
    let (tmp, pending) = setup("complete", NOTE, LINKED);
    // The hook compares exact paths; macOS temp paths are symlinked.
    let root = tmp.path().canonicalize().unwrap();
    let work = root.as_path();
    let note = work.join(NOTE);
    let changed = note.clone();
    let intent = applied_ledger_path(work).with_file_name(format!("{ID}.json"));
    let _hook = crate::atomic_file::PathTransactionTestHook::new(
        intent.clone(),
        "web-action:prepared",
        move || fs::write(&changed, "edited").unwrap(),
    );
    assert_held(&tmp, &pending);
    assert_eq!(fs::read_to_string(&note).unwrap(), "edited");
    assert!(list_records(work).unwrap().is_empty());
    assert!(!intent.exists() && !applied_ledger_path(work).exists());
}

#[test]
fn unreadable_intent_and_ledger_keep_one_hold_and_one_next_step() {
    let _home = Home::new();
    for label in ["Receipt intent", "applied.jsonl"] {
        let (tmp, pending) = setup("upsert", NOTE, CONTENT);
        let work = tmp.path();
        let ledger = applied_ledger_path(work);
        let evidence = if label == "Receipt intent" {
            ledger.with_file_name(format!("{ID}.json"))
        } else {
            ledger
        };
        fs::create_dir_all(evidence.parent().unwrap()).unwrap();
        fs::write(&evidence, [u8::MAX]).unwrap();

        let result = apply(&tmp);
        assert_eq!((result.applied, result.skipped, result.stale), (0, 0, 1));
        let reason = result.items[0].reason.as_deref().unwrap();
        assert!(
            reason.starts_with(&format!("Receipt {ID}: Web action held: {label}: ")),
            "{reason}"
        );
        assert_eq!(reason.matches("Web action held:").count(), 1, "{reason}");
        assert_eq!(reason.matches("Review ").count(), 1, "{reason}");
        assert!(reason.contains("Review the pending receipt"), "{reason}");
        assert!(pending.is_file());
        assert_eq!(fs::read(evidence).unwrap(), [u8::MAX]);
        assert!(list_records(work).unwrap().is_empty());
    }
}

#[test]
fn damaged_ledger_identifies_the_receipt_and_line_without_discarding_the_row() {
    let _home = Home::new();
    let (tmp, pending) = setup("complete", NOTE, LINKED);
    let work = tmp.path();
    let row = legacy_row(work, "complete", "prepared");
    let saved = fs::read(&row).unwrap();
    let ledger = applied_ledger_path(work);
    fs::create_dir_all(ledger.parent().unwrap()).unwrap();
    fs::write(&ledger, "\n{").unwrap();
    let result = apply(&tmp);
    let reason = result.items[0].reason.as_deref().unwrap();
    assert!(
        reason.contains(ID) && reason.contains("applied.jsonl line 2") && reason.contains("Review"),
        "{reason}"
    );
    assert!(pending.exists());
    assert_eq!(fs::read(&row).unwrap(), saved);
    assert_eq!(fs::read_to_string(work.join(NOTE)).unwrap(), LINKED);
}

#[test]
fn legacy_unsent_completion_restarts_only_on_the_original_note() {
    let _home = Home::new();
    for status in ["prepared", "ready"] {
        let (tmp, pending) = setup("complete", NOTE, LINKED);
        legacy_row(tmp.path(), "complete", status);
        assert_reapplied_once(&tmp, &pending, "legacy");
    }
}

fn legacy_done_note() -> String {
    format!("---\nstatus: done\ngoogleTaskId: fake\ndone: 2026-08-16\ncompletedAt: {NOW}\n---\n# Done\n")
}

#[test]
fn legacy_completed_move_requires_the_exact_archived_blob_and_provider_link() {
    let _home = Home::new();
    let done = legacy_done_note();
    for fault in ["none", "archive", "provider", "missing"] {
        let (tmp, pending) = setup("complete", NOTE, &done);
        let work = tmp.path();
        let record = legacy_row(work, "complete", "ready");
        fs::create_dir_all(work.join("tasks/archive")).unwrap();
        fs::rename(work.join(NOTE), work.join(ARCHIVE)).unwrap();
        match fault {
            "archive" => fs::write(work.join(ARCHIVE), "another task").unwrap(),
            "provider" => {
                let mut row = list_records(work).unwrap().pop().unwrap();
                row.google_task_id = "different".into();
                write_record(work, &row).unwrap();
            }
            "missing" => fs::remove_file(work.join(ARCHIVE)).unwrap(),
            _ => (),
        }
        let before = fs::read(&record).unwrap();
        if fault == "none" {
            let result = apply(&tmp);
            assert_eq!((result.applied, result.skipped), (0, 1), "{result:?}");
            assert!(!pending.exists() && applied_ledger_path(work).is_file());
            assert_eq!(fs::read_to_string(work.join(ARCHIVE)).unwrap(), done);
        } else {
            assert_held(&tmp, &pending);
            assert!(!applied_ledger_path(work).exists());
        }
        assert_eq!(fs::read(&record).unwrap(), before);
        assert_eq!(list_records(work).unwrap().len(), 1);
    }
}

#[test]
fn legacy_synced_effects_are_acknowledged_once_without_requeuing() {
    let _home = Home::new();
    let done = legacy_done_note();
    for (op, content, destination) in [
        ("complete", done.as_str(), ARCHIVE),
        ("upsert", LINKED, NOTE),
    ] {
        let (tmp, pending) = setup(op, NOTE, content);
        let work = tmp.path();
        let receipt = fs::read(&pending).unwrap();
        let applied = applied_path_for(work, &pending).unwrap();
        let file = legacy_row(work, op, "synced");
        if op == "complete" {
            fs::create_dir_all(work.join("tasks/archive")).unwrap();
            fs::rename(work.join(NOTE), work.join(ARCHIVE)).unwrap();
        }
        let saved = fs::read(&file).unwrap();
        for redelivery in [false, true] {
            if redelivery {
                fs::write(&pending, &receipt).unwrap();
            }
            let result = apply(&tmp);
            assert_eq!(
                (result.applied, result.skipped, result.stale),
                (0, 1, 0),
                "{op}: {result:?}"
            );
            assert!(!pending.exists());
            assert_eq!(fs::read(&applied).unwrap(), receipt);
            assert_eq!(fs::read_to_string(work.join(destination)).unwrap(), content);
            assert_eq!(list_records(work).unwrap().len(), 1);
            assert_eq!(fs::read(&file).unwrap(), saved);
            let ledger = fs::read_to_string(applied_ledger_path(work)).unwrap();
            assert_eq!(ledger.lines().count(), 1);
            assert!(ledger.contains(ID));
        }
    }
}

#[test]
fn legacy_synced_near_misses_stay_pending_without_acknowledgement() {
    let _home = Home::new();
    for (field, value) in [
        ("googleTaskId", serde_json::json!("")),
        ("googleTaskId", serde_json::json!("other")),
        ("attempts", serde_json::json!(1)),
        ("lastError", serde_json::json!("uncertain")),
        ("nextRetryAt", serde_json::json!(NOW)),
        ("createdAt", serde_json::json!("invalid")),
        ("updatedAt", serde_json::json!("invalid")),
        ("status", serde_json::json!("syncing")),
    ] {
        // A missing ID must fail even if it matches the original unlinked note.
        let content = if value == "" { CONTENT } else { LINKED };
        let (tmp, pending) = setup("upsert", NOTE, content);
        let work = tmp.path();
        let file = legacy_row(work, "upsert", "synced");
        let mut row: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        row[field] = value;
        fs::write(&file, row.to_string()).unwrap();
        let saved = fs::read(&file).unwrap();
        assert_held(&tmp, &pending);
        assert!(!applied_ledger_path(work).exists(), "{field}: {row}");
        assert!(
            !applied_path_for(work, &pending).unwrap().exists(),
            "{field}: {row}"
        );
        assert_eq!(fs::read(&file).unwrap(), saved, "{field}: {row}");
        assert_eq!(fs::read_to_string(work.join(NOTE)).unwrap(), content);
    }
}

#[test]
fn legacy_matching_queue_finishes_acknowledgement_without_a_second_effect() {
    let _home = Home::new();
    let (tmp, pending) = setup("upsert", NOTE, CONTENT);
    let work = tmp.path();
    let row = legacy_row(work, "upsert", "ready");
    let original = fs::read(&row).unwrap();
    interrupt(&tmp, "ledger");
    assert_eq!(apply(&tmp).skipped, 1);
    assert!(!pending.exists());
    assert_eq!(list_records(work).unwrap().len(), 1);
    assert_eq!(fs::read(row).unwrap(), original);
    assert_eq!(
        fs::read_to_string(applied_ledger_path(work))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

/// Versions up to 1.1.40 did not read `google_task_id`; the row of a later one has it.
#[test]
fn legacy_row_of_a_note_with_the_other_spelling_is_acknowledged() {
    let _home = Home::new();
    let content =
        "---\nstatus: active\ngoogle_task_id: fake\ngoogle_task_list_id: list\n---\n# Test\n";
    for (id, list, matches) in [
        ("", None, true),
        ("fake", Some("list"), true),
        ("", Some("list"), false),
        ("other", Some("list"), false),
    ] {
        let (tmp, pending) = setup("upsert", NOTE, content);
        let work = tmp.path();
        let file = legacy_row(work, "upsert", "ready");
        let mut row: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        row["googleTaskId"] = id.into();
        row["googleTaskListId"] = list.into();
        fs::write(&file, row.to_string()).unwrap();
        if matches {
            assert_eq!(apply(&tmp).skipped, 1, "{id} {list:?}");
            assert!(!pending.exists());
        } else {
            assert_held(&tmp, &pending);
        }
        assert_eq!(list_records(work).unwrap().len(), 1);
    }
}

#[test]
fn ambiguous_legacy_row_names_receipt_and_blocking_evidence_without_mutating_it() {
    let _home = Home::new();
    for fault in [
        "changed note",
        "attempts",
        "provider",
        "payload",
        "syncing",
        "last error",
    ] {
        let (tmp, pending) = setup("upsert", NOTE, CONTENT);
        let work = tmp.path();
        let file = legacy_row(work, "upsert", "ready");
        let mut record = list_records(work).unwrap().pop().unwrap();
        match fault {
            "changed note" => fs::write(work.join(NOTE), "New note").unwrap(),
            "attempts" => record.attempts = 1,
            "provider" => record.google_task_id = "returned-id".into(),
            "payload" => record.payload.as_mut().unwrap().title = "Other task".into(),
            "syncing" => record.status = OutboxStatus::Syncing,
            _ => record.last_error = Some("provider outcome unknown".into()),
        }
        write_record(work, &record).unwrap();
        let saved = fs::read(&file).unwrap();
        let outcome = apply(&tmp);
        assert_eq!(
            (outcome.applied, outcome.skipped, outcome.stale),
            (0, 0, 1),
            "{fault}"
        );
        let reason = outcome.items[0].reason.as_deref().unwrap();
        assert!(
            reason.contains(ID) && reason.contains("Review"),
            "{fault}: {reason}"
        );
        assert!(
            reason.contains("note") || reason.contains("outbox"),
            "{reason}"
        );
        assert_eq!(fs::read(&file).unwrap(), saved);
        assert!(pending.is_file() && !applied_ledger_path(work).exists());
    }
}

#[test]
fn interrupted_preparation_or_unarchived_note_never_proves_completion() {
    let _home = Home::new();
    for (op, content, stage) in [
        ("upsert", CONTENT, "prepare"),
        ("complete", LINKED, "prepare"),
        ("complete", CONTENT, "prepare"),
        ("complete", LINKED, "note"),
        ("complete", CONTENT, "note"),
    ] {
        let (tmp, pending) = setup(op, NOTE, content);
        let work = tmp.path();
        interrupt(&tmp, stage);
        let note = fs::read_to_string(work.join(NOTE)).unwrap();
        let before = list_records(work).unwrap();
        if stage == "prepare" {
            assert_eq!(note, content);
            assert!(before.is_empty());
        } else if content == LINKED {
            assert_eq!(before[0].status, OutboxStatus::Prepared);
        }
        recover_outbox(work).unwrap();
        assert_held(&tmp, &pending);
        assert_eq!(list_records(work).unwrap(), before);
        assert_eq!(fs::read_to_string(work.join(NOTE)).unwrap(), note);
        assert!(!work.join(ARCHIVE).exists());
        assert!(!applied_ledger_path(work).exists());
    }
}

#[test]
fn missing_or_changed_postimage_and_damaged_intent_are_held() {
    let _home = Home::new();
    for damage in ["deleted", "changed", "intent", "source", "outbox"] {
        let (tmp, pending) = setup("complete", NOTE, LINKED);
        let work = tmp.path();
        interrupt(&tmp, "archive");
        let archive = work.join(ARCHIVE);
        match damage {
            "deleted" => fs::remove_file(&archive).unwrap(),
            "changed" => fs::write(&archive, "other").unwrap(),
            "source" => fs::write(work.join(NOTE), LINKED).unwrap(),
            "intent" => fs::write(
                applied_ledger_path(work).with_file_name(format!("{ID}.json")),
                "{",
            )
            .unwrap(),
            _ => {
                let mut row = list_records(work).unwrap().pop().unwrap();
                row.google_task_id = "different".into();
                write_record(work, &row).unwrap();
            }
        }
        let before = list_records(work).unwrap();
        assert_held(&tmp, &pending);
        assert_eq!(list_records(work).unwrap(), before);
        assert!(!applied_ledger_path(work).exists());
    }
}

#[test]
fn conflicting_pending_requests_hold_both_before_any_effect() {
    let _home = Home::new();
    let (tmp, first) = setup("upsert", NOTE, CONTENT);
    let other = first.with_file_name("other.yaml");
    fs::write(
        &other,
        fs::read_to_string(&first)
            .unwrap()
            .replace("upsert", "complete"),
    )
    .unwrap();
    assert_eq!(apply(&tmp).stale, 2);
    assert!(first.exists() && other.exists());
    assert_eq!(fs::read_to_string(tmp.path().join(NOTE)).unwrap(), CONTENT);
    assert!(list_records(tmp.path()).unwrap().is_empty());
}

#[test]
fn changed_note_after_blob_check_never_retargets_the_receipt() {
    let _home = Home::new();
    for op in ["complete", "upsert"] {
        let (tmp, pending) = setup(op, NOTE, CONTENT);
        let note = tmp.path().canonicalize().unwrap().join(NOTE);
        let changed = note.clone();
        let _hook = crate::atomic_file::PathTransactionTestHook::new(
            note.clone(),
            "web-action:blob-checked",
            move || fs::write(&changed, "New note\n").unwrap(),
        );
        assert_held(&tmp, &pending);
        assert_eq!(fs::read_to_string(note).unwrap(), "New note\n");
        assert!(list_records(tmp.path()).unwrap().is_empty());
        assert!(!tmp.path().join(ARCHIVE).exists());
        assert!(!applied_ledger_path(tmp.path()).exists());
    }
}

#[test]
fn ledger_digest_still_binds_the_id_after_archive_cleanup() {
    let _home = Home::new();
    let (tmp, pending) = setup("upsert", NOTE, CONTENT);
    let work = tmp.path();
    let original = fs::read_to_string(&pending).unwrap();
    assert_eq!(apply(&tmp).applied, 1);
    fs::remove_file(applied_path_for(work, &pending).unwrap()).unwrap();
    let previous = list_records(work).unwrap();
    let ack = fs::read(applied_ledger_path(work)).unwrap();
    for changed in [
        original.replace("owner@", "other@"),
        format!("{original}future: true\n"),
    ] {
        fs::write(&pending, changed).unwrap();
        assert_held(&tmp, &pending);
        assert_eq!(list_records(work).unwrap(), previous);
        assert_eq!(fs::read(applied_ledger_path(work)).unwrap(), ack);
    }
    fs::write(&pending, original).unwrap();
    assert_eq!(apply(&tmp).skipped, 1);
}

#[test]
fn ready_record_without_acknowledgement_cannot_drain_even_if_intent_was_lost() {
    let _home = Home::new();
    let (tmp, pending) = setup("upsert", NOTE, CONTENT);
    let work = tmp.path();
    interrupt(&tmp, "upsert");
    fs::remove_file(applied_ledger_path(work).with_file_name(format!("{ID}.json"))).unwrap();
    let before = list_records(work).unwrap();
    // Neither the drain alone nor an explicit apply against changed bytes
    // can acknowledge this row.
    let held = crate::today_outbox::task_integrations_drain(
        work_path(&tmp),
        NOW.into(),
        Some(work.join("no-provider").to_string_lossy().into_owned()),
    )
    .unwrap();
    assert_eq!((held.blocked, held.drained), (1, 0));
    assert!(held.reason_of(&before[0].id).unwrap().contains(ID));
    fs::write(work.join(NOTE), "Changed after the intent disappeared").unwrap();
    assert_held(&tmp, &pending);
    let result = crate::today_outbox::task_integrations_drain(
        work_path(&tmp),
        NOW.into(),
        Some(work.join("no-provider").to_string_lossy().into_owned()),
    )
    .unwrap();
    assert_eq!((result.blocked, result.drained), (1, 0));
    assert_eq!(list_records(work).unwrap(), before);
    assert!(!applied_ledger_path(work).exists());
}

#[test]
fn damaged_applied_copy_in_another_month_is_not_absent_evidence() {
    let _home = Home::new();
    let (tmp, pending) = setup("upsert", NOTE, CONTENT);
    let work = tmp.path();
    let archive = work
        .join(APPLIED_ROOT)
        .join("2026-07")
        .join(format!("{ID}.yaml"));
    fs::create_dir_all(archive.parent().unwrap()).unwrap();
    fs::write(&archive, "{").unwrap();
    assert_held(&tmp, &pending);
    assert!(list_records(work).unwrap().is_empty());
    assert!(!applied_ledger_path(work).exists());
}

#[test]
fn legacy_id_is_preserved_and_needs_its_original_receipt() {
    let _home = Home::new();
    let (tmp, pending) = setup("upsert", NOTE, CONTENT);
    let work = tmp.path();
    let ledger = applied_ledger_path(work);
    let row =
        serde_json::json!({"id": ID, "operation":"upsert", "taskPath": NOTE, "appliedAt": NOW})
            .to_string();
    fs::create_dir_all(ledger.parent().unwrap()).unwrap();
    fs::write(&ledger, &row).unwrap();
    let original = fs::read_to_string(&pending).unwrap();
    assert_held(&tmp, &pending);
    let applied = applied_path_for(work, &pending).unwrap();
    fs::create_dir_all(applied.parent().unwrap()).unwrap();
    fs::write(applied, &original).unwrap();
    assert_eq!(apply(&tmp).skipped, 1);
    assert!(list_records(work).unwrap().is_empty());
    assert_eq!(fs::read_to_string(&ledger).unwrap(), row);
    write_receipt(work, OTHER_ID, &original.replace(ID, OTHER_ID));
    assert_eq!(apply(&tmp).applied, 1);
    let history = fs::read_to_string(&ledger).unwrap();
    assert_eq!(history.lines().next(), Some(row.as_str()));
    assert_eq!(history.lines().count(), 2);
}

#[test]
fn apply_names_only_the_requests_of_the_accepted_actions() {
    let _home = Home::new();
    let (tmp, first) = setup("upsert", NOTE, CONTENT);
    let work = tmp.path();
    let original = fs::read_to_string(&first).unwrap();
    let stale_note = "tasks/active/other.md";
    fs::write(work.join(stale_note), "---\nstatus: active\n---\n# Old\n").unwrap();
    let stale = write_receipt(
        work,
        OTHER_ID,
        &original.replace(ID, OTHER_ID).replace(NOTE, stale_note),
    );
    // Someone edited the second note after the web asked for the change.
    let changed = "---\nstatus: waiting\n---\n# Changed\n";
    fs::write(work.join(stale_note), changed).unwrap();

    let outcome = apply(&tmp);
    assert_eq!((outcome.applied, outcome.stale), (1, 1), "{outcome:?}");
    let rows = list_records(work).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(outcome.outbox_ids, vec![rows[0].id.clone()]);
    assert_eq!(outcome.queued_ids, outcome.outbox_ids);
    assert_eq!(outcome.list_problem, None);
    assert_eq!(fs::read_to_string(work.join(stale_note)).unwrap(), changed);
    assert!(stale.exists());
    assert!(!receipt_intent::pending(work, &rows[0]).unwrap());

    // The action was accepted before, so applying it again names nothing: its
    // row waits for a run that lists it.
    fs::write(&first, &original).unwrap();
    let replay = apply(&tmp);
    assert_eq!((replay.skipped, replay.outbox_ids.len()), (1, 0));
    assert_eq!(list_records(work).unwrap(), rows);
}

#[test]
fn apply_says_when_it_cannot_read_its_requests() {
    use crate::atomic_file::PathTransactionTestHook;
    let _home = Home::new();
    // (what breaks between the apply and the listing, requests still named)
    for (case, named) in [("one file", 1), ("a file as the folder", 0), ("gone", 0)] {
        let (tmp, first) = setup("upsert", NOTE, CONTENT);
        let work = tmp.path().canonicalize().unwrap();
        let other = "tasks/active/other.md";
        fs::write(work.join(other), CONTENT).unwrap();
        let original = fs::read_to_string(&first).unwrap();
        write_receipt(
            &work,
            OTHER_ID,
            &original.replace(ID, OTHER_ID).replace(NOTE, other),
        );
        let outbox = work.join(".maru/today/outbox");
        let broken = std::sync::Arc::new(std::sync::Mutex::new(PathBuf::new()));
        let hook = {
            let (work, outbox, broken) = (work.clone(), outbox.clone(), broken.clone());
            PathTransactionTestHook::new(work.clone(), "web-action:before-listing", move || {
                let path = if case == "one file" {
                    let rows = list_records(&work).unwrap();
                    outbox.join(format!("{}.json", rows[0].id))
                } else {
                    fs::rename(&outbox, work.join("moved")).unwrap();
                    outbox.clone()
                };
                if case != "gone" {
                    fs::write(&path, "{broken").unwrap();
                }
                *broken.lock().unwrap() = path;
            })
        };
        let outcome = apply(&tmp);
        drop(hook);
        // The actions stay applied, and the answer says that requests are missing.
        assert_eq!((outcome.applied, outcome.stale), (2, 0), "{outcome:?}");
        assert_eq!(outcome.outbox_ids.len(), named, "{outcome:?}");
        assert_eq!(outcome.queued_ids.len(), 2, "{outcome:?}");
        let problem = outcome.list_problem.expect("names the problem");
        let broken = broken.lock().unwrap();
        assert!(problem.contains(&*broken.to_string_lossy()), "{problem}");
    }
}

#[test]
fn the_drain_after_an_apply_leaves_a_stale_action_and_older_rows_alone() {
    let _home = Home::new();
    let (tmp, stale) = setup("upsert", NOTE, CONTENT);
    let work = tmp.path();
    let original = fs::read_to_string(&stale).unwrap();
    // Stopped between its row and its acknowledgement, then the note changed.
    interrupt(&tmp, "upsert");
    fs::write(work.join(NOTE), "---\nstatus: waiting\n---\n# Changed\n").unwrap();
    let mut older = list_records(work).unwrap().pop().unwrap();
    older.id = "older".into();
    older.web_action_id = None;
    older.task_path = "tasks/active/older.md".into();
    write_record(work, &older).unwrap();
    let applied_note = "tasks/active/other.md";
    fs::write(work.join(applied_note), CONTENT).unwrap();
    let applied = write_receipt(
        work,
        OTHER_ID,
        &original.replace(ID, OTHER_ID).replace(NOTE, applied_note),
    );
    let intent = applied_ledger_path(work).with_file_name(format!("{ID}.json"));
    let row = |id: &str| work.join(".maru/today/outbox").join(format!("{id}.json"));
    let stale_row = list_records(work)
        .unwrap()
        .into_iter()
        .find(|row| row.web_action_id.as_deref() == Some(ID))
        .unwrap();
    assert!(intent.exists());

    let outcome = apply(&tmp);
    assert_eq!((outcome.applied, outcome.stale), (1, 1), "{outcome:?}");
    assert!(!applied.exists());
    assert_eq!(outcome.outbox_ids.len(), 1);
    let watched = [
        work.join(NOTE),
        intent,
        stale,
        row(&stale_row.id),
        row(&older.id),
    ];
    let read = || {
        watched
            .iter()
            .map(|path| fs::read(path).unwrap())
            .collect::<Vec<_>>()
    };
    let before = read();
    let calls = work.join("calls.log");
    let gws = work.join("gws");
    crate::test_support::write_executable_fixture(
        &gws,
        format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\necho '{{\"id\":\"g-new\"}}'\n",
            calls.display()
        ),
        0o755,
    )
    .unwrap();

    let sent = crate::today_outbox::drain_counting(
        work_path(&tmp),
        NOW.into(),
        Some(gws.to_string_lossy().into_owned()),
        Some(&outcome.outbox_ids),
        |_| true,
    )
    .unwrap();
    assert_eq!(
        (sent.drained, sent.blocked, sent.failed),
        (1, 0, 0),
        "{sent:?}"
    );
    assert_eq!(fs::read_to_string(&calls).unwrap().lines().count(), 1);
    assert_eq!(read(), before);
}

#[test]
fn a_chosen_row_keeps_its_record_while_the_approval_log_is_unreadable() {
    let _home = Home::new();
    let (tmp, _) = setup("upsert", NOTE, CONTENT);
    let work = tmp.path();
    let row = blocked_web_upsert(&tmp);
    let path = work
        .join(".maru/today/outbox")
        .join(format!("{}.json", row.id));
    let before = fs::read(&path).unwrap();
    fs::write(applied_ledger_path(work), "{").unwrap();

    let outcome = crate::today_outbox::drain_counting(
        work_path(&tmp),
        NOW.into(),
        Some(work.join("no-provider").to_string_lossy().into_owned()),
        Some(std::slice::from_ref(&row.id)),
        |_| true,
    )
    .unwrap();
    assert_eq!((outcome.blocked, outcome.drained), (1, 0));
    assert!(outcome.reason_of(&row.id).unwrap().contains(ID));
    assert_eq!(fs::read(&path).unwrap(), before);
}
