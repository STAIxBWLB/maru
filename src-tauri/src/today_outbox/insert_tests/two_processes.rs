//! Another Maru process that sends for the same workspace (#790). A second handle
//! on the lock file stands for it: the system locks each handle on its own.

use super::*;

impl Fixture {
    fn lock_file(&self) -> PathBuf {
        send_lock::path(self.work()).unwrap()
    }

    fn other_process(&self) -> fs::File {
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
        let busy = send_lock::nobody_sends(fx.work()).map(|lock| lock.is_none());
        fs::write(&go, "").unwrap();
        assert_eq!(run.join().unwrap().drained, 1);
        assert_eq!(busy, Ok(true));
    });
    assert_eq!(fx.record(&row.id).status, OutboxStatus::Synced);
    assert!(send_lock::nobody_sends(fx.work()).unwrap().is_some());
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
