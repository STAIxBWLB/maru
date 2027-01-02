//! Another Maru process that sends for the same workspace (#790). A second handle
//! on the lock file stands for it: the system locks each handle on its own.

use super::*;

impl Fixture {
    fn lock_file(&self) -> PathBuf {
        send_lock::path(self.work()).unwrap()
    }

    fn sending(&self) -> Result<send_lock::SendLock, String> {
        let request = outbox_transaction_request(self.work())?;
        with_path_transactions(request, |lease| send_lock::sending(lease, self.work()))
    }

    fn nobody_sends(&self) -> Result<Option<send_lock::SendLock>, String> {
        let request = outbox_transaction_request(self.work())?;
        with_path_transactions(request, |lease| send_lock::nobody_sends(lease, self.work()))
    }

    pub(super) fn other_process(&self) -> fs::File {
        fs::create_dir_all(self.lock_file().parent().unwrap()).unwrap();
        fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.lock_file())
            .unwrap()
    }

    fn interrupted(&self, rel: &str) -> OutboxRecord {
        self.note(rel, NOTE);
        self.set(rel, "googleTaskId", Some("g-1"));
        let mut row = self.insert(rel);
        row.google_task_id = "g-1".into();
        row.status = OutboxStatus::Syncing;
        write_record(self.work(), &row).unwrap();
        row
    }
}

#[test]
fn a_request_that_another_process_sends_is_not_taken_as_interrupted() {
    let fx = Fixture::new();
    let row = fx.interrupted("tasks/active/task.md");
    let before = fs::read(record_path(fx.work(), &row.id)).unwrap();
    let gws = fx.gws("gws", CREATED);
    let other = fx.other_process();
    other.try_lock_shared().unwrap();

    let outcome = fx.drain(&gws, LATER);
    assert_eq!((outcome.drained, outcome.error), (0, None));
    assert_eq!(recover_outbox(fx.work()).unwrap().recovered, 0);
    let after = fs::read(record_path(fx.work(), &row.id)).unwrap();
    assert_eq!((fx.calls(""), after), (0, before));

    // The system frees the lock of a process that ended.
    drop(other);
    assert_eq!(fx.drain(&gws, LATER).drained, 1);
    assert_eq!(fx.record(&row.id).status, OutboxStatus::Synced);
}

#[test]
fn another_request_is_still_sent_while_another_process_sends() {
    let fx = Fixture::new();
    let theirs = fx.interrupted("tasks/active/theirs.md");
    fx.note("tasks/active/ours.md", NOTE);
    let ours = fx.insert("tasks/active/ours.md");
    let other = fx.other_process();
    other.try_lock_shared().unwrap();

    assert_eq!(fx.drain(&fx.gws("gws", CREATED), LATER).drained, 1);
    assert_eq!(fx.record(&ours.id).status, OutboxStatus::Synced);
    assert_eq!(fx.record(&theirs.id).status, OutboxStatus::Syncing);
}

#[test]
fn the_lock_is_held_during_the_call_and_free_after_it() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let row = fx.insert("tasks/active/task.md");
    let started = fx.work().join("started");
    let go = fx.work().join("go");
    let gws = fx.gws(
        "gws-slow",
        &format!(
            "touch '{}'\nn=0\nwhile [ ! -e '{}' ] && [ $n -lt 600 ]; do sleep 0.05; n=$((n+1)); done\n{CREATED}",
            started.display(),
            go.display()
        ),
    );
    std::thread::scope(|scope| {
        let run = scope.spawn(|| fx.drain(&gws, NOW));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !started.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let busy = fx.nobody_sends().map(|lock| lock.is_none());
        fs::write(&go, "").unwrap();
        assert_eq!(run.join().unwrap().drained, 1);
        assert_eq!(busy, Ok(true));
    });
    assert_eq!(fx.record(&row.id).status, OutboxStatus::Synced);
    assert!(fx.nobody_sends().unwrap().is_some());
}

#[test]
fn a_child_process_that_starts_does_not_keep_the_lock() {
    let fx = Fixture::new();
    let lock = fx.sending().unwrap();
    let copy = lock.copy();
    drop(lock);
    assert!(fx.nobody_sends().unwrap().is_some());
    drop(copy);
}

#[test]
fn nothing_is_sent_or_stored_without_the_lock() {
    let fx = Fixture::new();
    fx.note("tasks/active/task.md", NOTE);
    let row = fx.insert("tasks/active/task.md");
    // Values that a request takes from its note only when it is sent.
    fx.set("tasks/active/task.md", "googleTaskId", Some("g-note"));
    fx.set("tasks/active/task.md", "googleTaskListId", Some("list-9"));
    let note = fx.work().join("tasks/active/task.md");
    let before = fs::read(&note).unwrap();
    let gws = fx.gws("gws", CREATED);
    let other = fx.other_process();
    other.try_lock().unwrap();

    let outcome = fx.drain(&gws, NOW);
    assert_eq!(outcome.drained, 0);
    let held = fx.record(&row.id);
    let reason = held.last_error.clone().unwrap();
    assert!(
        reason.contains("Nothing was sent. Another Maru process"),
        "{reason}"
    );
    assert_ne!(held.status, OutboxStatus::Syncing);
    assert_eq!(
        (&held.google_task_id, &held.google_task_list_id),
        (&row.google_task_id, &row.google_task_list_id)
    );
    assert_eq!((fx.calls(""), fs::read(&note).unwrap()), (0, before));

    drop(other);
    fx.drain(&gws, LATER);
    assert_eq!(fx.record(&row.id).status, OutboxStatus::Synced);
}

#[test]
fn a_lock_that_cannot_be_checked_stops_no_other_row() {
    let fx = Fixture::new();
    let row = fx.interrupted("tasks/active/task.md");
    // Its local change never happened, so a recovery drops it.
    let mut unfinished = fx.insert("tasks/active/task.md");
    unfinished.op = OutboxOp::Complete;
    unfinished.google_task_id = "g-2".into();
    unfinished.status = OutboxStatus::Prepared;
    write_record(fx.work(), &unfinished).unwrap();
    fs::create_dir_all(fx.lock_file()).unwrap();

    // An insert that is due needs the lock too: held with its reason, no call.
    fx.note("tasks/active/due.md", NOTE);
    let due = fx.insert("tasks/active/due.md");
    let note = fx.work().join("tasks/active/due.md");
    let outcome = drain_reporting(
        fx.work_path(),
        LATER.to_string(),
        Some(fx.gws("gws", CREATED)),
        None,
        |_| true,
    )
    .unwrap();
    let reason = fx.record(&due.id).last_error.unwrap();
    assert!(reason.contains("Cannot use the send lock"), "{reason}");
    assert_eq!(fs::read_to_string(&note).unwrap(), NOTE);
    let error = outcome.error.unwrap();
    assert!(
        error.contains("Cannot tell whether another Maru process"),
        "{error}"
    );
    assert!(error.contains("send lock"), "{error}");
    assert_eq!(fx.calls(""), 0);
    assert_eq!(fx.record(&row.id).status, OutboxStatus::Syncing);
    assert!(!record_path(fx.work(), &unfinished.id).exists());
    fs::remove_dir(fx.lock_file()).unwrap();
}

/// The other process stored the new ID and has not written it into the note yet.
#[test]
fn a_chosen_request_that_another_process_has_is_not_ended_from_its_note() {
    for usable in [true, false] {
        let fx = Fixture::new();
        let rel = "tasks/active/task.md";
        fx.note(rel, NOTE);
        let mut row = fx.insert(rel);
        fx.set(rel, "googleTaskInsert", Some(&row.id));
        row.google_task_id = "g-1".into();
        row.link_pending = Some(true);
        row.status = OutboxStatus::Syncing;
        write_record(fx.work(), &row).unwrap();
        let files = [record_path(fx.work(), &row.id), fx.work().join(rel)];
        let before = files.each_ref().map(|file| fs::read(file).unwrap());
        let gws = fx.gws("gws", CREATED);
        let ids = [row.id.clone()];
        let chosen = || {
            let gws = Some(gws.clone());
            drain_reporting(fx.work_path(), LATER.into(), gws, Some(&ids), |_| true).unwrap()
        };
        let other = usable.then(|| fx.other_process());
        match &other {
            Some(file) => file.try_lock_shared().unwrap(),
            None => fs::create_dir_all(fx.lock_file()).unwrap(),
        }

        let outcome = chosen();
        assert_eq!((outcome.drained, outcome.unfinished.len()), (0, 1));
        let left = &outcome.unfinished[0];
        assert_eq!(
            (left.state, left.other_sync),
            (UnfinishedState::NotSent, usable)
        );
        let why = if usable { "Another sync" } else { "send lock" };
        assert!(left.reason.contains(why), "{}", left.reason);
        let after = files.each_ref().map(|file| fs::read(file).unwrap());
        assert_eq!(after, before);

        // With the lock free, the same choice ends it without a call.
        if other.is_none() {
            fs::remove_dir(fx.lock_file()).unwrap();
        }
        drop(other);
        assert_eq!(chosen().drained, 1);
        assert_eq!(fx.record(&row.id).status, OutboxStatus::Synced);
        assert_eq!(fx.calls(""), 0);
    }
}

#[test]
fn an_error_of_the_run_does_not_hide_that_the_lock_could_not_be_checked() {
    let fx = Fixture::new();
    fx.interrupted("tasks/active/task.md");
    fx.note("tasks/active/due.md", NOTE);
    fx.insert("tasks/active/due.md");
    fs::create_dir_all(fx.lock_file()).unwrap();
    let missing = fx.work().join("no-gws").to_string_lossy().into_owned();
    let gws_error = resolve_gws(Some(&missing)).unwrap_err();
    let outcome =
        drain_reporting(fx.work_path(), LATER.into(), Some(missing), None, |_| true).unwrap();
    let error = outcome.error.unwrap();
    assert!(error.starts_with(&gws_error), "{error}");
    assert!(
        error.contains("Cannot tell whether another Maru process"),
        "{error}"
    );
    fs::remove_dir(fx.lock_file()).unwrap();
}

#[cfg(unix)]
#[test]
fn a_link_to_the_workspace_leads_to_the_same_lock() {
    let fx = Fixture::new();
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("work");
    std::os::unix::fs::symlink(fx.work(), &link).unwrap();
    assert_eq!(send_lock::path(&link).unwrap(), fx.lock_file());
    assert_ne!(send_lock::path(links.path()).unwrap(), fx.lock_file());
}

/// The app and `maru calendar-sync` both show the error of the run as it is.
#[cfg(unix)]
#[test]
fn a_failure_after_the_lock_check_does_not_hide_it() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    fs::write(
        fx.work().join("workspace.config.yaml"),
        "task_management:\n  timezone: Asia/Seoul\n  google:\n    calendar:\n      default_calendar: main\n      calendars:\n        main: { id: c_main@group.calendar.google.com, label: Main }\n",
    )
    .unwrap();
    let row = fx.interrupted("tasks/active/task.md");
    fs::create_dir_all(fx.lock_file()).unwrap();
    let gws = Some(fx.gws("gws", CREATED));
    // A row that the recovery drops, in a folder that refuses it: after the
    // interrupted row, and before it, where the recovery does not reach that one.
    for id in [format!("{}-z", row.id), "0".to_string()] {
        let mut dropped = row.clone();
        dropped.id = id;
        dropped.op = OutboxOp::Complete;
        dropped.status = OutboxStatus::Prepared;
        write_record(fx.work(), &dropped).unwrap();
        let outbox = outbox_dir_for(fx.work());
        fs::set_permissions(&outbox, fs::Permissions::from_mode(0o500)).unwrap();

        let opened = recover_outbox(fx.work()).unwrap_err();
        let drained = drain_reporting(fx.work_path(), LATER.into(), gws.clone(), None, |_| true)
            .map(|outcome| outcome.error.unwrap());
        let synced = crate::calendar_sync::calendar_sync_run(
            fx.work_path(),
            None,
            gws.clone(),
            LATER.into(),
            false,
        );
        fs::set_permissions(&outbox, fs::Permissions::from_mode(0o700)).unwrap();
        for error in [opened, drained.unwrap(), synced.unwrap_err()] {
            assert!(
                error.contains("Cannot drop prepared outbox record"),
                "{error}"
            );
            assert!(
                error.contains("Cannot use the send lock"),
                "{}: {error}",
                dropped.id
            );
        }
        assert_eq!(fx.record(&row.id).status, OutboxStatus::Syncing);
        fs::remove_file(record_path(fx.work(), &dropped.id)).unwrap();
    }
    fs::remove_dir(fx.lock_file()).unwrap();
}

/// Opening Today stores no reason in a row that it leaves.
#[test]
fn the_list_tells_why_an_interrupted_request_could_not_be_checked() {
    let fx = Fixture::new();
    fx.note("tasks/active/due.md", NOTE);
    fx.insert("tasks/active/due.md");
    fs::create_dir_all(fx.lock_file()).unwrap();
    let unchecked = || read_task_integrations(fx.work_path()).unwrap().unchecked;
    assert_eq!(unchecked(), None);

    // A run that cannot send finds the same problem, but leaves no interrupted row.
    let outcome = fx.run(&fx.gws("gws", CREATED), NOW);
    let problem = outcome.lock_problem.unwrap();
    let held = list_records(fx.work()).unwrap().remove(0);
    assert!(held.last_error.unwrap().contains(&format!("{problem}. ")));
    let sent = fx.interrupted("tasks/active/sent.md");
    assert_eq!(unchecked(), None);
    fs::remove_file(record_path(fx.work(), &sent.id)).unwrap();

    let row = fx.interrupted("tasks/active/task.md");
    let before = fs::read(record_path(fx.work(), &row.id)).unwrap();
    let error = recover_outbox(fx.work()).unwrap_err();
    assert_eq!(unchecked(), Some(error));
    assert_eq!(fs::read(record_path(fx.work(), &row.id)).unwrap(), before);

    // Another process finishes it and sends it again, which nobody has to check.
    fx.stored(row.clone(), |row| row.updated_at = LATER.into());
    assert_eq!(unchecked(), None);
    write_record(fx.work(), &row).unwrap();

    // Mended: the next recovery finds out, also while another process sends.
    fs::remove_dir(fx.lock_file()).unwrap();
    let other = fx.other_process();
    other.try_lock_shared().unwrap();
    assert_eq!(recover_outbox(fx.work()).unwrap().recovered, 0);
    assert_eq!(unchecked(), None);
    drop(other);
    assert_eq!(recover_outbox(fx.work()).unwrap().recovered, 1);
}

/// The command is declared read-only.
#[test]
fn reading_the_list_creates_no_lock_file() {
    let fx = Fixture::new();
    fx.interrupted("tasks/active/task.md");
    let atask = fx.work().join(".maru/atask.lock");
    let _ = fs::remove_file(&atask);
    assert!(!fx.lock_file().exists());

    let listing = read_task_integrations(fx.work_path()).unwrap();
    assert_eq!((listing.records.len(), listing.unchecked), (1, None));
    assert_eq!((fx.lock_file().exists(), atask.exists()), (false, false));
}

/// Run one test in a process of its own, which has its own lock folder.
#[cfg(unix)]
fn alone(test: &str, tmp: &Path) {
    let module = module_path!().split_once("::").unwrap().1;
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("{module}::{test}"), "--include-ignored"])
        .env("TMPDIR", tmp)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success() && text.contains("1 passed"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_test_run_leaves_no_lock_folder_behind() {
    let tmp = tempfile::tempdir().unwrap();
    alone("reading_the_list_creates_no_lock_file", tmp.path());
    let left: Vec<_> = fs::read_dir(tmp.path()).unwrap().flatten().collect();
    assert!(left.is_empty(), "{left:?}");
}

/// The own request is no interrupted one that this process could not check.
#[test]
fn a_lock_that_works_again_ends_the_reason_when_a_request_is_sent() {
    let fx = Fixture::new();
    let row = fx.interrupted("tasks/active/task.md");
    fs::create_dir_all(fx.lock_file()).unwrap();
    recover_outbox(fx.work()).unwrap_err();
    fs::remove_dir(fx.lock_file()).unwrap();

    let lock = fx.sending().unwrap();
    let listing = read_task_integrations(fx.work_path()).unwrap();
    assert_eq!(listing.records[0].status, row.status);
    assert_eq!(listing.unchecked, None);
    drop(lock);
}

/// A workspace whose lock Maru cannot even try: opening and syncing both say so.
#[cfg(unix)]
#[test]
fn a_workspace_lock_that_fails_is_the_error_of_the_recovery() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    fx.interrupted("tasks/active/task.md");
    let maru = fx.work().join(".maru");
    let mode = fs::metadata(&maru).unwrap().permissions();
    fs::set_permissions(&maru, fs::Permissions::from_mode(0o300)).unwrap();
    let recovery = recover_outbox(fx.work());
    let open = crate::today_store::today_open(
        fx.work_path(),
        NOW.into(),
        "Asia/Seoul".into(),
        "04:00".into(),
        "23:00".into(),
    );
    fs::set_permissions(&maru, mode).unwrap();
    for error in [recovery.unwrap_err(), open.unwrap_err()] {
        assert!(error.contains("Check"), "{error}");
    }
}

#[test]
fn a_run_announces_the_lock_file() {
    let fx = Fixture::new();
    let request = outbox_transaction_request(fx.work()).unwrap();
    with_path_transactions(request, |lease| lease.ensure_covered([fx.lock_file()])).unwrap();
}

/// A path that no transaction can name stops only what needs the lock.
#[cfg(unix)]
#[test]
fn a_lock_that_cannot_be_announced_stops_only_requests_that_need_it() {
    let fx = Fixture::new();
    fx.note("tasks/active/ready.md", NOTE);
    let ready = fx.insert("tasks/active/ready.md");
    // The task is open again, so its note ends the completion without a call.
    let linked = fx.row("tasks/active/linked.md", OutboxStatus::Ready, None);
    fx.set(&linked.task_path, "googleTaskId", Some("g-9"));
    let linked = fx.stored(linked, |record| {
        record.op = OutboxOp::Complete;
        record.google_task_id = "g-9".into();
    });
    let lock = fx.lock_file();
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&lock, &lock).unwrap();
    assert!(PathTransactionRequest::new([lock.clone()]).is_err());

    let outcome = fx.run(&fx.gws("gws", CREATED), NOW);
    fs::remove_file(&lock).unwrap();
    assert_eq!(outcome.error, None);
    assert_eq!(fx.record(&linked.id).status, OutboxStatus::Synced);
    let reason = fx.record(&ready.id).last_error.unwrap();
    assert!(reason.contains("Cannot use the send lock"), "{reason}");
    assert_eq!(fx.calls(""), 0);
}

/// The path can be named again after the transaction was admitted without it.
#[cfg(unix)]
#[test]
fn a_lock_file_that_was_not_announced_is_not_created() {
    let fx = Fixture::new();
    let lock = fx.lock_file();
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&lock, &lock).unwrap();
    let request = outbox_transaction_request(fx.work()).unwrap();
    with_path_transactions(request, |lease| {
        fs::remove_file(&lock).unwrap();
        for error in [
            send_lock::sending(lease, fx.work()).unwrap_err(),
            send_lock::nobody_sends(lease, fx.work()).unwrap_err(),
        ] {
            assert!(error.contains("its path changed meanwhile"), "{error}");
        }
        Ok(())
    })
    .unwrap();
    assert!(!lock.exists());
    assert!(fx.sending().is_ok());
}

#[cfg(unix)]
#[test]
fn a_lock_folder_that_cannot_be_read_stops_the_requests_that_need_it() {
    let tmp = tempfile::tempdir().unwrap();
    alone("with_a_lock_folder_that_cannot_be_read", tmp.path());
}

/// Files can be made in the folder, but no transaction can name them. All tests of a
/// process share the folder.
#[cfg(unix)]
#[test]
#[ignore = "changes the lock folder; the test above runs it in a process of its own"]
fn with_a_lock_folder_that_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    fx.note("tasks/active/ready.md", NOTE);
    let ready = fx.insert("tasks/active/ready.md");
    let interrupted = fx.interrupted("tasks/active/task.md");
    // The task is open again, so its note ends the completion without a call.
    let linked = fx.row("tasks/active/linked.md", OutboxStatus::Ready, None);
    fx.set(&linked.task_path, "googleTaskId", Some("g-9"));
    let linked = fx.stored(linked, |record| {
        record.op = OutboxOp::Complete;
        record.google_task_id = "g-9".into();
    });
    let lock = fx.lock_file();
    let folder = lock.parent().unwrap();
    fs::create_dir_all(folder).unwrap();
    fs::set_permissions(folder, fs::Permissions::from_mode(0o300)).unwrap();

    let outcome = fx.run(&fx.gws("gws", CREATED), NOW);
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!lock.exists());
    assert_eq!(fx.calls(""), 0);
    assert_eq!(fx.record(&linked.id).status, OutboxStatus::Synced);
    assert_eq!(fx.record(&interrupted.id).status, OutboxStatus::Syncing);
    let reason = fx.record(&ready.id).last_error.unwrap();
    for text in [reason, outcome.error.unwrap()] {
        assert!(text.contains("Permission denied"), "{text}");
    }
}
