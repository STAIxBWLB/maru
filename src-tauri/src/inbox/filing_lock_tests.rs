//! #814: Maru and another program that follows `docs/filing-lock.md`.

use super::*;
use crate::atomic_file::phase08_06::Home;
use crate::atomic_file::PathTransactionTestHook;
use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const LOCK: &str = "inbox/_state/achan.lock";
const LEDGER: &str = "inbox/_state/index.jsonl";
const LOOSE: &str = "inbox/downloads/gmail/note.md";
const CHANNELS: &str = "  channels:\n    kakao:\n      provider: kakao\n      kind: bundle\n      dedupe: sha256\n      drop_paths: [drop/kakao]\n";

struct Fixture {
    _home: Home,
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new(paths: &str) -> Self {
        let home = Home::new();
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let fx = Self {
            _home: home,
            _tmp: tmp,
            root,
        };
        fx.write(
            "workspace.config.yaml",
            &format!("inbox:\n  root: inbox\n{paths}{CHANNELS}"),
        );
        for id in ["a", "b"] {
            let item = format!("inbox/items/pending/{id}");
            let manifest = format!("id: {id}\nstatus: pending\nchannel: kakao\n");
            fx.write(&format!("{item}/manifest.yaml"), &manifest);
            fx.write(&format!("{item}/raw/chat.txt"), id);
        }
        fx.write("inbox/drop/kakao/drop.txt", "dropped");
        fx.write(LOOSE, "loose");
        fx.write(LEDGER, "{\"item_id\":\"earlier\"}\n");
        fx
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.root.join(rel)).unwrap()
    }

    /// Every file and folder with its bytes.
    fn tree(&self) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        WalkDir::new(&self.root)
            .into_iter()
            .map(|entry| entry.unwrap().into_path())
            .map(|path| {
                (
                    path.clone(),
                    path.is_file().then(|| fs::read(path).unwrap()),
                )
            })
            .collect()
    }

    /// A handle of its own: the system keeps its lock apart from the one of Maru.
    fn handle(&self, rel: &str) -> File {
        let path = self.root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut options = File::options();
        options.read(true).write(true).create(true).truncate(false);
        options.open(path).unwrap()
    }

    fn decide(&self, id: &str, decision: &str) -> Result<InboxDecisionOutcome, String> {
        self.decide_within(id, decision, &mut { filing_lock::WAIT })
    }

    fn decide_within(
        &self,
        id: &str,
        decision: &str,
        wait: &mut Duration,
    ) -> Result<InboxDecisionOutcome, String> {
        let parent = PathTransactionParent::capture(&self.root)?;
        let config = inbox_settings::load_runtime_config_or_legacy(&self.root)?;
        let inbox = inbox_settings::resolve_runtime_root(&self.root, &config)?;
        let decision = InboxApplyDecision {
            item_dir: format!("inbox/items/pending/{id}"),
            decision: decision.into(),
            destination: Some("projects/rise".into()),
            classification: None,
            project: None,
        };
        apply_inbox_decisions_blocking(&self.root, &parent, &config, &inbox, &decision, wait)
    }

    fn trash(
        &self,
        kind: &str,
        rel: &str,
        trasher: impl FnMut(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        let config = inbox_settings::load_runtime_config_or_legacy(&self.root)?;
        let target = InboxTrashTarget {
            id: rel.into(),
            kind: kind.into(),
            path: rel.into(),
        };
        let rows = trash_inbox_items_with(&self.root, &config, vec![target], trasher);
        rows[0].error.clone().map_or(Ok(()), Err)
    }

    /// Each operation that needs the lock, by name.
    fn every_operation(&self) -> Vec<(&'static str, Result<(), String>)> {
        let never = |_: &Path| panic!("the item went to the trash without the lock");
        let target = Some("projects/rise".to_string());
        vec![
            ("accept", self.decide("a", "accept").map(drop)),
            ("reject", self.decide("a", "reject").map(drop)),
            (
                "trash a",
                self.trash("pendingItem", "inbox/items/pending/a", never),
            ),
            (
                "trash drop",
                self.trash("dropFile", "inbox/drop/kakao/drop.txt", never),
            ),
            (
                "accept file",
                accept_inbox_item_at(&self.root, LOOSE.into(), target).map(drop),
            ),
            (
                "reject file",
                reject_inbox_item_at(&self.root, LOOSE.into()).map(drop),
            ),
        ]
    }
}

/// The other program, when the test below starts this binary again.
#[test]
fn child_that_files() {
    let Some(path) = std::env::var_os("MARU_FILING_TEST_LOCK") else {
        return;
    };
    let file = File::options().read(true).write(true).open(path).unwrap();
    file.lock().unwrap();
    println!("filing-ready");
    std::io::stdout().flush().unwrap();
    std::io::stdin().read_line(&mut String::new()).unwrap();
}

fn other_program(lock: &Path) -> Child {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "inbox::filing_lock_tests::child_that_files",
            "--nocapture",
        ])
        .env("MARU_FILING_TEST_LOCK", lock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut text = String::new();
    while !text.contains("filing-ready") {
        assert_ne!(
            reader.read_line(&mut text).unwrap(),
            0,
            "ended early: {text}"
        );
    }
    // The child still prints when it ends.
    child.stdout = Some(reader.into_inner());
    child
}

#[test]
fn nothing_changes_while_another_program_files_and_a_retry_adds_one_row() {
    let fx = Fixture::new("");
    drop(fx.handle(LOCK));
    let mut other = other_program(&fx.root.join(LOCK));
    let before = fx.tree();

    for (name, result) in fx.every_operation() {
        let error = result.unwrap_err();
        assert!(error.starts_with("inbox_busy: "), "{name}: {error}");
        assert!(error.contains("try again"), "{name}: {error}");
    }
    assert_eq!(fx.tree(), before);

    other.stdin.take().unwrap().write_all(b"end\n").unwrap();
    assert!(other.wait().unwrap().success());
    fx.decide("a", "accept").unwrap();
    let rows = fx.read(LEDGER);
    assert_eq!(rows.lines().count(), 2, "{rows}");
    assert!(rows.starts_with("{\"item_id\":\"earlier\"}\n"), "{rows}");
    assert_eq!(rows.matches("\"item_id\":\"a\"").count(), 1, "{rows}");
    assert!(rows.ends_with('\n'), "{rows}");
    assert_eq!(fx.read("projects/rise/chat.txt"), "a");
}

#[test]
fn the_row_goes_into_a_ledger_that_was_replaced_during_the_wait() {
    for decision in ["accept", "reject"] {
        let fx = Fixture::new("");
        let other = Arc::new(fx.handle(LOCK));
        other.lock().unwrap();
        let (root, held) = (fx.root.clone(), other.clone());
        let waits = Arc::new(AtomicUsize::new(0));
        let count = waits.clone();
        let _hook =
            PathTransactionTestHook::new(fx.root.join(LOCK), "filing-lock-busy", move || {
                if count.fetch_add(1, Ordering::SeqCst) == 0 {
                    let next = root.join("inbox/_state/next");
                    fs::write(&next, "{\"item_id\":\"theirs\"}\n").unwrap();
                    fs::rename(next, root.join(LEDGER)).unwrap();
                    held.unlock().unwrap();
                }
            });

        fx.decide("a", decision).unwrap();
        assert_eq!(waits.load(Ordering::SeqCst), 1);
        let rows = fx.read(LEDGER);
        assert_eq!(rows.lines().count(), 2, "{rows}");
        assert!(rows.starts_with("{\"item_id\":\"theirs\"}\n"), "{rows}");
        assert!(rows.contains("\"item_id\":\"a\""), "{rows}");
    }
}

#[test]
fn an_item_that_was_filed_during_the_wait_is_left_to_the_other_program() {
    let fx = Fixture::new("");
    let other = Arc::new(fx.handle(LOCK));
    other.lock().unwrap();
    let (root, held) = (fx.root.clone(), other.clone());
    let _hook = PathTransactionTestHook::new(fx.root.join(LOCK), "filing-lock-busy", move || {
        let item = root.join("inbox/items/pending/a");
        if item.exists() {
            fs::create_dir_all(root.join("inbox/items/done")).unwrap();
            fs::rename(item, root.join("inbox/items/done/a")).unwrap();
            held.unlock().unwrap();
        }
    });

    assert_eq!(fx.decide("a", "accept").unwrap_err(), "inbox_item_missing");
    assert_eq!(fx.read(LEDGER).lines().count(), 1);
    assert!(!fx.root.join("projects").exists());
}

#[test]
fn the_lock_is_held_until_the_last_write_and_free_after_it() {
    let fx = Fixture::new("");
    let other = Arc::new(fx.handle(LOCK));
    let (peer, seen) = (other.clone(), Arc::new(AtomicUsize::new(0)));
    let count = seen.clone();
    let item = fx.root.join("inbox/items/pending/a");
    let _hook = PathTransactionTestHook::new(item, "before-item-move", move || {
        assert!(matches!(peer.try_lock(), Err(TryLockError::WouldBlock)));
        count.fetch_add(1, Ordering::SeqCst);
    });
    fx.decide("a", "accept").unwrap();
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    other.try_lock().unwrap();
    other.unlock().unwrap();

    fx.trash("pendingItem", "inbox/items/pending/b", |path| {
        assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)));
        fs::remove_dir_all(path).map_err(|err| err.to_string())
    })
    .unwrap();
    other.try_lock().unwrap();
}

#[test]
fn a_child_process_that_starts_does_not_keep_the_lock() {
    let fx = Fixture::new("");
    let path = fx.root.join(LOCK);
    let files = filing_lock::files(&fx.root).unwrap();
    let request = PathTransactionRequest::new([path]).unwrap();
    with_path_transactions(request, |lease| {
        let wait = &mut Duration::ZERO;
        let lock = filing_lock::take(lease, &fx.root, files.as_ref(), wait)?.unwrap();
        let copy = lock.copy();
        drop(lock);
        fx.handle(LOCK).try_lock().unwrap();
        drop(copy);
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_lock_file_is_never_changed_or_replaced() {
    let fx = Fixture::new("");
    fx.write(LOCK, "kept");
    let same = fx.handle(LOCK);
    fx.decide("a", "accept").unwrap();
    fx.decide("b", "reject").unwrap();
    fx.trash("dropFile", "inbox/drop/kakao/drop.txt", |path| {
        fs::remove_file(path).map_err(|err| err.to_string())
    })
    .unwrap();
    assert_eq!(fx.read(LOCK), "kept");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let now = fs::symlink_metadata(fx.root.join(LOCK)).unwrap();
        assert_eq!(now.ino(), same.metadata().unwrap().ino());
    }
    drop(same);
}

#[test]
fn a_lock_that_is_no_regular_file_stops_every_operation() {
    let fx = Fixture::new("");
    let lock = fx.root.join(LOCK);
    fs::create_dir(&lock).unwrap();
    let refused = |fx: &Fixture| {
        let before = fx.tree();
        for (name, result) in fx.every_operation() {
            let error = result.unwrap_err();
            assert!(
                error.starts_with("Cannot use the inbox lock"),
                "{name}: {error}"
            );
            assert!(error.contains("regular file"), "{name}: {error}");
        }
        assert_eq!(fx.tree(), before);
    };
    refused(&fx);

    #[cfg(unix)]
    {
        fs::remove_dir(&lock).unwrap();
        fx.write("elsewhere.lock", "theirs");
        std::os::unix::fs::symlink(fx.root.join("elsewhere.lock"), &lock).unwrap();
        refused(&fx);
        assert!(fs::symlink_metadata(&lock).unwrap().is_symlink());
    }
}

#[test]
fn the_lock_follows_the_state_folder_and_not_the_ledger() {
    let paths = "  paths:\n    drop: drop\n    items: items\n    pending: items/pending\n    done: items/done\n    failed: items/failed\n    duplicate: items/duplicate\n    state: machine/state\n    receipts: logs/rows.jsonl\n";
    let fx = Fixture::new(paths);
    let lock = "inbox/machine/state/achan.lock";
    let files = filing_lock::files(&fx.root).unwrap().unwrap();
    assert_eq!(files.lock, fx.root.join(lock));

    let elsewhere = [fx.handle(LOCK), fx.handle("inbox/logs/achan.lock")];
    elsewhere.iter().for_each(|file| file.lock().unwrap());
    fx.decide("a", "accept").unwrap();
    assert_eq!(fx.read("inbox/logs/rows.jsonl").lines().count(), 1);

    let other = fx.handle(lock);
    other.lock().unwrap();
    assert!(fx
        .decide("b", "accept")
        .unwrap_err()
        .starts_with("inbox_busy: "));
}

#[test]
fn a_state_folder_that_changes_during_the_wait_stops_the_operation() {
    let fx = Fixture::new("");
    let other = Arc::new(fx.handle(LOCK));
    other.lock().unwrap();
    let (root, held) = (fx.root.clone(), other.clone());
    let _hook = PathTransactionTestHook::new(fx.root.join(LOCK), "filing-lock-busy", move || {
        let config = format!("inbox:\n  root: other\n{CHANNELS}");
        fs::write(root.join("workspace.config.yaml"), config).unwrap();
        held.unlock().unwrap();
    });
    let error = reject_inbox_item_at(&fx.root, LOOSE.into()).unwrap_err();
    assert!(error.contains("configuration changed"), "{error}");
    assert_eq!(fx.read(LOOSE), "loose");
}

#[test]
fn a_batch_waits_once_and_then_tries_each_item_once() {
    let fx = Fixture::new("");
    let other = fx.handle(LOCK);
    other.lock().unwrap();
    let tries = Arc::new(AtomicUsize::new(0));
    let count = tries.clone();
    let _hook = PathTransactionTestHook::new(fx.root.join(LOCK), "filing-lock-busy", move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let mut wait = filing_lock::WAIT;
    fx.decide_within("a", "accept", &mut wait).unwrap_err();
    assert_eq!(wait, Duration::ZERO);
    let first = tries.swap(0, Ordering::SeqCst);
    assert!(first > 1, "{first}");
    fx.decide_within("b", "accept", &mut wait).unwrap_err();
    assert_eq!(tries.load(Ordering::SeqCst), 1);

    other.unlock().unwrap();
    fx.decide_within("b", "accept", &mut wait).unwrap();
}

#[test]
fn a_workspace_without_an_inbox_section_gets_no_lock_file() {
    let fx = Fixture::new("");
    fx.write("workspace.config.yaml", "name: plain\n");
    fx.write(".maru/inbox.json", "{\"inboxRoot\":\"inbox/downloads\"}");
    fs::remove_dir_all(fx.root.join("inbox/_state")).unwrap();
    assert_eq!(filing_lock::files(&fx.root), Ok(None));
    accept_inbox_item_at(&fx.root, LOOSE.into(), Some("projects/rise".into())).unwrap();
    assert_eq!(fx.read("projects/rise/note.md"), "loose");
    assert!(!fx.root.join("_state").exists());
    assert!(!fx.root.join("inbox/_state").exists());
}

#[test]
fn a_read_only_workspace_gets_no_lock_file() {
    let fx = Fixture::new("");
    crate::scratchpad::phase08_08::registry(&fx.root, "readOnly");
    let before = fx.tree();
    for (name, result) in fx.every_operation() {
        let error = result.unwrap_err();
        assert!(
            error.contains("Workspace writes are blocked"),
            "{name}: {error}"
        );
    }
    assert_eq!(fx.tree(), before);
}

const PATHS: &str = "  paths:\n    drop: drop\n    items: items\n    pending: items/pending\n    done: items/done\n    failed: items/failed\n    duplicate: items/duplicate\n";

/// The older inbox folder and the configured drop folders have lists of their own.
/// The first row is a folder on the disk as `gmail` and in the section as `Gmail`.
#[test]
fn items_in_a_folder_that_the_state_shares_stay_where_they_are() {
    for (state, ledger, drops) in [
        (
            "downloads/Gmail/state",
            "downloads/Gmail/state/rows.jsonl",
            "drop/kakao",
        ),
        (
            "downloads/gmail/state",
            "_state/index.jsonl",
            "downloads/gmail/state/incoming",
        ),
        ("_state", "Downloads/gmail/rows.jsonl", "drop/kakao"),
        ("drop", "_state/index.jsonl", "drop/kakao"),
        ("_state", "drop/kakao/rows.jsonl", "drop/kakao"),
    ] {
        let fx = Fixture::new(&format!(
            "{PATHS}    state: {state}\n    receipts: {ledger}\n"
        ));
        let config = fx.read("workspace.config.yaml");
        let config = config.replace("[drop/kakao]", &format!("[{drops}]"));
        fx.write("workspace.config.yaml", &config);
        let items = [
            "downloads/gmail/state/incoming/note.txt",
            "drop/kakao/drop.txt",
        ];
        fx.write(&format!("inbox/{}", items[0]), "note");
        let (older, kakao) = (
            state.contains("ownloads") || ledger.contains("ownloads"),
            drops,
        );
        let before = fx.tree();

        let (filter, settings) = (ScanFilter::default(), inbox_settings::load(&fx.root));
        let list = scan_inbox_with_settings(&fx.root, &settings, &filter);
        let shared = |result: Result<(), String>| {
            let error = result.unwrap_err();
            assert!(error.contains("a folder of their own"), "{state}: {error}");
        };
        let never = |_: &Path| panic!("an item beside the state went to the trash");
        if older {
            shared(list.map(drop));
            shared(
                accept_inbox_item_at(&fx.root, LOOSE.into(), Some("projects/rise".into()))
                    .map(drop),
            );
            shared(reject_inbox_item_at(&fx.root, LOOSE.into()).map(drop));
            shared(fx.trash("dropFile", LOOSE, never));
        } else {
            assert_eq!(list.unwrap().len(), 2);
        }
        let root = fx.root.to_string_lossy().to_string();
        let entries = scan_inbox_entries(root, None, None);
        if !older || kakao != "drop/kakao" {
            let item = if older { items[0] } else { items[1] };
            shared(entries.map(drop));
            shared(fx.trash("dropFile", &format!("inbox/{item}"), never));
        } else {
            assert!(entries
                .unwrap()
                .iter()
                .any(|entry| entry.kind == "dropFile"));
        }
        // Waiting for the lock may leave its empty file.
        let mut after = fx.tree();
        after.retain(|path, _| before.contains_key(path));
        assert_eq!(after, before);
    }
}

#[test]
fn reviewed_and_processed_items_beside_the_state_stay_where_they_are() {
    for (ledger, pending) in [
        ("items/pending/rows.jsonl", true),
        ("items/done/logs/index.jsonl", false),
    ] {
        let fx = Fixture::new(&format!(
            "{PATHS}    state: _state\n    receipts: {ledger}\n"
        ));
        fx.write(&format!("inbox/{ledger}"), "");
        let never = |_: &Path| panic!("the ledger went to the trash");
        let root = fx.root.to_string_lossy().to_string();
        let config = inbox_settings::load_runtime_config_or_legacy(&fx.root).unwrap();
        let processed =
            scan_processed_items_with_config(&fx.root, &config, None, None, None, None).map(drop);
        let mut results = vec![fx.decide("a", "accept").map(drop)];
        if pending {
            results.push(fx.decide("a", "reject").map(drop));
            results.push(fx.trash("pendingItem", "inbox/items/pending/a", never));
            results.push(scan_inbox_entries(root, None, None).map(drop));
        } else {
            results.push(processed);
            results.push(fx.trash("processedItem", "inbox/items/done/logs", never));
        }
        for result in results {
            let error = result.unwrap_err();
            assert!(error.contains("a folder of their own"), "{error}");
        }
        assert!(fx.root.join("inbox/items/pending/a/raw/chat.txt").is_file());
        assert!(!fx.root.join("projects/rise").exists());
        assert!(fx.root.join("inbox").join(ledger).is_file());
    }
}

#[test]
fn a_missing_lock_file_needs_the_right_to_create() {
    let fx = Fixture::new("");
    let registry = crate::vault_list::workspace_registry_path().unwrap();
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let rights = serde_json::json!({"canRead": true, "canCreate": false, "canModify": false, "canDelete": true, "canRenameMove": true, "canShare": false, "canManageMembers": false});
    let row = serde_json::json!({"label": "No create", "path": fx.root, "visibility": "private", "provider": "nextcloud", "writePolicy": "direct", "permissionSummary": {"role": "9", "source": "manual", "capabilities": rights}});
    fs::write(
        registry,
        serde_json::json!({"workspaces": [row]}).to_string(),
    )
    .unwrap();

    let before = fx.tree();
    for (name, result) in fx.every_operation() {
        assert!(result.is_err(), "{name}");
    }
    assert_eq!(fx.tree(), before);

    drop(fx.handle(LOCK));
    fx.trash("dropFile", "inbox/drop/kakao/drop.txt", |path| {
        fs::remove_file(path).map_err(|err| err.to_string())
    })
    .unwrap();
}

#[test]
fn a_row_starts_on_a_line_of_its_own() {
    for (before, rows) in [("{\"item_id\":\"earlier\"}", 2), ("", 1)] {
        let fx = Fixture::new("");
        fx.write(LEDGER, before);
        fx.decide("a", "accept").unwrap();
        let text = fx.read(LEDGER);
        assert_eq!(text.lines().count(), rows, "{text}");
        for line in text.lines() {
            serde_json::from_str::<serde_json::Value>(line).unwrap();
        }
    }
}

/// The lock needs only what the contract names, also where Maru asks for more.
#[test]
fn a_section_that_only_achan_can_use_still_has_its_lock() {
    let channel = "  channels:\n    kakao:\n      provider: local\n      kind: file\n      drop_paths: [drop/kakao]\n";
    for (paths, state) in [
        ("", "inbox/_state"),
        ("  paths:\n    state: machine\n", "inbox/machine"),
        ("  paths:\n    receipts: rows.jsonl\n", "inbox/_state"),
    ] {
        let fx = Fixture::new("");
        let config = format!("inbox:\n  root: inbox\n{paths}{channel}");
        fx.write("workspace.config.yaml", &config);
        reject_inbox_item_at(&fx.root, LOOSE.into()).unwrap();
        assert!(fx.root.join(state).join("achan.lock").is_file(), "{paths}");
    }
}

#[test]
fn a_section_that_names_no_usable_lock_stops_the_operation() {
    for (root, paths) in [
        ("inbox", "receipts: _state/achan.lock"),
        ("inbox", "receipts: _state/ACHAN.LOCK"),
        ("inbox", "state: ../elsewhere"),
        ("../inbox", "state: _state"),
    ] {
        let fx = Fixture::new("");
        let config = format!("inbox:\n  root: {root}\n  paths:\n    {paths}\n");
        fx.write("workspace.config.yaml", &config);
        let before = fx.tree();
        let error = reject_inbox_item_at(&fx.root, LOOSE.into()).unwrap_err();
        assert!(error.starts_with("Cannot find the inbox lock"), "{error}");
        assert_eq!(fx.tree(), before);
    }
}

/// A program that syncs the folder may replace the file while Maru waits for it.
#[test]
fn a_lock_that_was_replaced_during_the_wait_is_not_used() {
    let fx = Fixture::new("");
    let other = Arc::new(fx.handle(LOCK));
    other.lock().unwrap();
    let (root, held) = (fx.root.clone(), other.clone());
    let _hook = PathTransactionTestHook::new(fx.root.join(LOCK), "filing-lock-busy", move || {
        let next = root.join("inbox/_state/next");
        fs::write(&next, "").unwrap();
        fs::rename(next, root.join(LOCK)).unwrap();
        held.unlock().unwrap();
    });
    let error = fx.decide("a", "accept").unwrap_err();
    assert!(error.contains("was replaced"), "{error}");
    assert!(fx.root.join("inbox/items/pending/a").is_dir());
}

/// The list of processed items goes by the status in the file.
#[test]
fn a_moved_item_without_its_new_status_says_so() {
    let fx = Fixture::new("");
    let manifest = fx.root.join("inbox/items/pending/a/manifest.yaml");
    fs::write(&manifest, "- not\n- a\n- mapping: [\n").unwrap();
    let warning = fx.decide("a", "accept").unwrap().warning.unwrap();
    assert!(
        warning.contains("its status may not be done yet"),
        "{warning}"
    );
}

#[test]
fn a_moved_item_without_a_saved_receipt_says_so() {
    for decision in ["accept", "reject"] {
        let fx = Fixture::new("");
        fs::remove_file(fx.root.join(LEDGER)).unwrap();
        fs::create_dir(fx.root.join(LEDGER)).unwrap();
        let outcome = fx.decide("a", decision).unwrap();
        assert!(outcome.ok && Path::new(&outcome.target_path.unwrap()).is_dir());
        let warning = outcome.warning.unwrap();
        assert!(warning.contains("its receipt may be missing"), "{warning}");
        assert!(warning.contains("Do not move it again"), "{warning}");
    }
    assert_eq!(
        Fixture::new("").decide("a", "accept").unwrap().warning,
        None
    );
}

#[test]
fn a_batch_stops_when_the_layout_changes_between_two_items() {
    let fx = Fixture::new("");
    let config = inbox_settings::load_runtime_config_or_legacy(&fx.root).unwrap();
    let target = |id: &str| InboxTrashTarget {
        id: id.into(),
        kind: "pendingItem".into(),
        path: format!("inbox/items/pending/{id}"),
    };
    let rows = trash_inbox_items_with(&fx.root, &config, vec![target("a"), target("b")], |path| {
        let moved = format!("inbox:\n  root: other\n{CHANNELS}");
        fx.write("workspace.config.yaml", &moved);
        fs::remove_dir_all(path).map_err(|err| err.to_string())
    });
    assert!(rows[0].ok);
    let error = rows[1].error.clone().unwrap();
    assert!(error.contains("configuration changed"), "{error}");
    assert!(fx.root.join("inbox/items/pending/b").is_dir());

    // The change came before the first item.
    let parent = PathTransactionParent::capture(&fx.root).unwrap();
    let never = |_: &Path| panic!("an item of the old layout went to the trash");
    let (layout, left) = (Ok(Some(config.clone())), vec![target("b")]);
    let rows = trash_inbox_items_blocking(&fx.root, &parent, &layout, &config, left, never);
    assert!(!rows[0].ok);
}

/// Opening a pipe waits for its writer, and the lock would stay taken.
#[cfg(unix)]
#[test]
fn a_pipe_in_an_item_does_not_stop_the_sync() {
    let fx = Fixture::new("");
    let pipe = fx.root.join("inbox/items/pending/a/pipe");
    let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
    // SAFETY: `name` is a valid C string for the whole call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (done, wait) = std::sync::mpsc::channel();
    let item = fx.root.join("inbox/items/pending/a");
    std::thread::spawn(move || done.send(filing_lock::sync(&item).is_ok()));
    assert_eq!(wait.recv_timeout(Duration::from_secs(5)), Ok(true));
}
