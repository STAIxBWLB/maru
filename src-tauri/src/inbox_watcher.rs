// Phase 2 step 2: filesystem watcher layered on top of the polling
// `scan_inbox_drop` baseline. `notify` watches configured inbox drop/pending paths
// recursively; relevant create/modify/remove events are forwarded to the
// frontend via Tauri's event channel as batched `inbox://file_events` payloads.
//
// Lifecycle: the frontend calls `start_inbox_watcher(vault_path)` on
// vault activation and `stop_inbox_watcher()` on switch/quit. Replacing
// an active watcher transparently stops the previous one — the watcher
// handle is dropped, which `notify` interprets as unsubscribe, and the
// drain thread exits when the disconnected channel reports it.

use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{recommended_watcher, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::inbox_settings;

#[derive(Default, Clone)]
pub struct InboxWatcherState(pub Arc<Mutex<Option<RecommendedWatcher>>>);

/// Coalesce window for filesystem event bursts. A bulk drop of N files
/// produces one `inbox://file_events` emit per window instead of N emits
/// (and therefore N frontend re-scans).
const DEBOUNCE_MS: u64 = 150;

// One event triggers a frontend rescan. Bound callback work even for trees
// containing only empty directories, ignored names or unreadable entries.
const MAX_DIRECTORY_DEPTH: usize = 8;
const MAX_DIRECTORY_FILES: usize = 256;
const MAX_DIRECTORY_ENTRIES: usize = 1024;

/// One filesystem change inside an `inbox://file_events` batch. `kind` is
/// one of `added` / `modified` / `removed`. The current frontend re-runs
/// `scan_inbox_drop` (cheap, ~ms) on any batch and does not inspect the
/// payload; per-event fields are carried so a future consumer can apply
/// deltas without a re-scan.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxFileEvent {
    pub vault_path: String,
    pub abs_path: String,
    /// Path relative to the vault root (matches `InboxDropItem.relPath`).
    pub rel_path: String,
    /// First component under `inbox/downloads/` — kakao / telegram / gmail / sharepoint / etc.
    pub source: String,
    pub kind: String,
}

/// Payload emitted to the webview as `inbox://file_events` — one batch per
/// coalesce window, never one emit per path.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxFileEventsBatch {
    pub vault_path: String,
    pub events: Vec<InboxFileEvent>,
}

/// Drop consecutive duplicates of the same path+kind — a single save
/// typically produces a burst of identical modify events.
fn dedup_events(events: Vec<InboxFileEvent>) -> Vec<InboxFileEvent> {
    let mut out: Vec<InboxFileEvent> = Vec::with_capacity(events.len());
    for event in events {
        let dup = out
            .last()
            .is_some_and(|prev| prev.abs_path == event.abs_path && prev.kind == event.kind);
        if !dup {
            out.push(event);
        }
    }
    out
}

fn emit_batch<R: tauri::Runtime>(
    app: &AppHandle<R>,
    vault_path: &str,
    events: Vec<InboxFileEvent>,
) {
    let events = dedup_events(events);
    if events.is_empty() {
        return;
    }
    let _ = app.emit(
        "inbox://file_events",
        InboxFileEventsBatch {
            vault_path: vault_path.to_string(),
            events,
        },
    );
}

// Keep the prune relative to the matched root (PERF-04, WR-01). A configured
// drop directory may itself be named "build" or "dist".
fn watched_relative<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    let rel = path.strip_prefix(root).ok()?;
    if rel.components().any(|part| part == Component::ParentDir)
        || crate::paths::is_under_generated_dir(rel)
    {
        return None;
    }
    Some(rel)
}

// Follow the configured root just as start_inbox_watcher does. Check every
// component below it without following links, even on direct notifications.
fn watched_type(root: &Path, relative: &Path) -> Option<std::fs::FileType> {
    let mut path = root.to_path_buf();
    let mut kind = root.metadata().ok()?.file_type();
    for component in relative.components() {
        if !kind.is_dir() {
            return None;
        }
        path.push(component);
        kind = path.symlink_metadata().ok()?.file_type();
    }
    Some(kind)
}

fn forward_directory(dir: &Path, root: &Path, mut emit: impl FnMut(&Path)) {
    let mut walk = walkdir::WalkDir::new(dir)
        .follow_root_links(false)
        .follow_links(false)
        .min_depth(1)
        .max_depth(MAX_DIRECTORY_DEPTH)
        .into_iter();
    let mut files = 0;
    for _ in 0..MAX_DIRECTORY_ENTRIES {
        let Some(entry) = walk.next() else { break };
        let Ok(entry) = entry else { continue };
        if watched_relative(entry.path(), root).is_none() {
            if entry.file_type().is_dir() {
                walk.skip_current_dir();
            }
            continue;
        }
        if entry.file_type().is_file() {
            emit(entry.path());
            files += 1;
            if files == MAX_DIRECTORY_FILES {
                break;
            }
        }
    }
}

struct WatchRoot {
    lexical: PathBuf,
    canonical: Option<PathBuf>,
}

impl WatchRoot {
    fn new(lexical: PathBuf) -> Self {
        // FSEvents reports resolved paths. Resolve only the configured root at
        // startup, since an event can refer to a file that no longer exists.
        let canonical = lexical.canonicalize().ok().filter(|path| path != &lexical);
        Self { lexical, canonical }
    }
}

fn match_root(roots: &[WatchRoot], path: PathBuf) -> Option<(&Path, PathBuf)> {
    // A resolved alias may contain another configured root. Prefer the same
    // lexical match as before, regardless of the alias's registration order.
    if let Some(root) = roots.iter().find(|root| path.starts_with(&root.lexical)) {
        return Some((&root.lexical, path));
    }
    roots.iter().find_map(|root| {
        let suffix = path.strip_prefix(root.canonical.as_ref()?).ok()?;
        let mut rebased = root.lexical.clone();
        rebased.extend(suffix.components());
        Some((root.lexical.as_path(), rebased))
    })
}

fn forward_event(
    event: Event,
    roots: &[WatchRoot],
    vault: &Path,
    tx: &mpsc::Sender<InboxFileEvent>,
) {
    let kind = match event.kind {
        EventKind::Create(_) => "added",
        EventKind::Modify(_) => "modified",
        EventKind::Remove(_) => "removed",
        _ => return,
    };
    for path in event.paths {
        let Some((root, path)) = match_root(roots, path) else {
            continue;
        };
        let Some(rel) = watched_relative(&path, root) else {
            continue;
        };
        // Every descendant shares the directory's first root-relative component.
        let source = rel
            .components()
            .next()
            .and_then(|c| c.as_os_str().to_str())
            .filter(|value| !value.is_empty())
            .unwrap_or("downloads");
        let send = |file: &Path, kind: &str| {
            let _ = tx.send(InboxFileEvent {
                vault_path: vault.to_string_lossy().into_owned(),
                abs_path: file.to_string_lossy().into_owned(),
                rel_path: file
                    .strip_prefix(vault)
                    .unwrap_or(file)
                    .to_string_lossy()
                    .into_owned(),
                source: source.to_string(),
                kind: kind.to_string(),
            });
        };
        if kind == "removed" {
            send(&path, kind);
        } else if !rel.as_os_str().is_empty() {
            // A rename into a watched directory can be the only notification
            // for a complete item. Never expand the watched root itself.
            let Some(file_type) = watched_type(root, rel) else {
                continue;
            };
            if file_type.is_file() {
                send(&path, kind);
            } else if file_type.is_dir() {
                forward_directory(&path, root, |file| send(file, "added"));
            }
        }
    }
}

pub fn start_inbox_watcher<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: &InboxWatcherState,
    vault_path: String,
) -> Result<(), String> {
    let vault = PathBuf::from(&vault_path);
    if !vault.is_dir() {
        return Err(format!("Vault path is not a directory: {vault_path}"));
    }
    let config = inbox_settings::load_runtime_config_or_legacy(&vault)?;
    let inbox_root = inbox_settings::resolve_runtime_root(&vault, &config)?;
    let mut watch_roots = Vec::new();
    for channel in config.channels.values() {
        for drop_path in &channel.drop_paths {
            let path = inbox_settings::lexical_normalize_path(&inbox_root.join(drop_path));
            if path.is_dir() && !watch_roots.contains(&path) {
                watch_roots.push(path);
            }
        }
    }
    let pending = inbox_settings::lexical_normalize_path(&inbox_root.join(&config.paths.pending));
    if pending.is_dir() && !watch_roots.contains(&pending) {
        watch_roots.push(pending);
    }
    if watch_roots.is_empty() {
        return Err("No configured inbox drop or pending directories exist yet.".to_string());
    }

    let roots_for_handler: Vec<_> = watch_roots.iter().cloned().map(WatchRoot::new).collect();
    let (tx, rx) = mpsc::channel::<InboxFileEvent>();
    let mut watcher = recommended_watcher(move |res: Result<Event, notify::Error>| {
        if let Ok(event) = res {
            forward_event(event, &roots_for_handler, &vault, &tx);
        }
    })
    .map_err(|err| format!("watcher creation failed: {err}"))?;

    for root in &watch_roots {
        watcher
            .watch(root, RecursiveMode::Recursive)
            .map_err(|err| format!("watch start failed: {err}"))?;
    }

    // Drain thread (same shape as the scratchpad watcher): wait for the
    // first event, keep draining for the fixed DEBOUNCE_MS window,
    // then emit one batch. Exits when the watcher — and with it the
    // channel — is dropped on stop/restart.
    let vault_for_thread = vault_path;
    std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            let deadline = Instant::now() + Duration::from_millis(DEBOUNCE_MS);
            let mut events = vec![first];
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match rx.recv_timeout(remaining) {
                    Ok(event) => events.push(event),
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        emit_batch(&app, &vault_for_thread, events);
                        return;
                    }
                }
            }
            emit_batch(&app, &vault_for_thread, events);
        }
    });

    let mut guard = state
        .0
        .lock()
        .map_err(|err| format!("watcher state lock poisoned: {err}"))?;
    *guard = Some(watcher);
    Ok(())
}

pub fn stop_inbox_watcher(state: &InboxWatcherState) -> Result<(), String> {
    let mut guard = state
        .0
        .lock()
        .map_err(|err| format!("watcher state lock poisoned: {err}"))?;
    // Dropping the RecommendedWatcher unsubscribes the OS handle and ends
    // the drain thread via the disconnected channel.
    *guard = None;
    Ok(())
}

#[cfg(test)]
mod phase08_19_stage {
    use super::InboxWatcherState;
    use std::sync::{Arc, Mutex};

    pub(super) static STAGES: Mutex<Vec<(u64, usize, String, Arc<dyn Fn() + Send + Sync>)>> =
        Mutex::new(Vec::new());

    fn state_key(state: &InboxWatcherState) -> usize {
        Arc::as_ptr(&state.0) as usize
    }

    pub(super) fn register(
        id: u64,
        command: &str,
        state: &InboxWatcherState,
        callback: Arc<dyn Fn() + Send + Sync>,
    ) {
        STAGES
            .lock()
            .unwrap()
            .push((id, state_key(state), command.to_string(), callback));
    }

    pub(super) fn hit(command: &str, state: &InboxWatcherState) {
        let key = state_key(state);
        let callbacks: Vec<_> = STAGES
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, hook_key, name, _)| *hook_key == key && name == command)
            .map(|(_, _, _, callback)| callback.clone())
            .collect();
        for callback in callbacks {
            callback();
        }
    }
}

pub mod ipc {
    use super::*;

    #[tauri::command]
    pub async fn start_inbox_watcher<R: tauri::Runtime>(
        app: AppHandle<R>,
        state: State<'_, InboxWatcherState>,
        vault_path: String,
    ) -> Result<(), String> {
        let state = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            super::phase08_19_stage::hit("start_inbox_watcher", &state);
            super::start_inbox_watcher(app, &state, vault_path)
        })
        .await
        .map_err(|err| format!("start_inbox_watcher_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn stop_inbox_watcher(state: State<'_, InboxWatcherState>) -> Result<(), String> {
        let state = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            super::phase08_19_stage::hit("stop_inbox_watcher", &state);
            super::stop_inbox_watcher(&state)
        })
        .await
        .map_err(|err| format!("stop_inbox_watcher_task_failed: {err}"))?
    }
}

#[cfg(test)]
mod phase08_19 {
    use super::phase08_19_stage::STAGES;
    use super::*;
    use crate::atomic_file::phase08_06::run;
    use std::future::Future;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::Duration;
    use tauri::Manager;

    type TestApp = tauri::AppHandle<tauri::test::MockRuntime>;

    fn mock_app() -> tauri::App<tauri::test::MockRuntime> {
        let app = tauri::test::mock_app();
        app.manage(InboxWatcherState::default());
        app
    }

    fn vault_with_drop() -> tempfile::TempDir {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join(".maru")).unwrap();
        std::fs::write(
            vault.path().join(".maru/inbox.json"),
            r#"{"inboxRoot": "inbox/downloads", "sources": ["gmail"]}"#,
        )
        .unwrap();
        std::fs::create_dir_all(vault.path().join("inbox/downloads/gmail")).unwrap();
        vault
    }

    static NEXT_HOOK: AtomicU64 = AtomicU64::new(0);

    struct StageGuard(u64);
    impl Drop for StageGuard {
        fn drop(&mut self) {
            STAGES.lock().unwrap().retain(|(id, _, _, _)| *id != self.0);
        }
    }

    fn boundary<F, T>(command: &'static str, app: &TestApp, future: F)
    where
        F: Future<Output = Result<T, String>> + Send + 'static,
        T: Send + 'static,
    {
        let (entered_tx, mut entered_rx) = tauri::async_runtime::channel(1);
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let id = NEXT_HOOK.fetch_add(1, Ordering::SeqCst);
        let callback: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            entered_tx
                .blocking_send(std::thread::current().id())
                .unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            panic!("fixture worker failure");
        });
        super::phase08_19_stage::register(
            id,
            command,
            app.state::<InboxWatcherState>().inner(),
            callback,
        );
        let _guard = StageGuard(id);
        run(async move {
            let caller = std::thread::current().id();
            let mut future = Box::pin(future);
            assert!(
                std::future::poll_fn(|cx| std::task::Poll::Ready(future.as_mut().poll(cx)))
                    .await
                    .is_pending(),
                "{command} must yield until its blocking worker completes"
            );
            let worker = entered_rx.recv().await.expect("worker entry");
            let mut yielded = false;
            std::future::poll_fn(|cx| {
                if yielded {
                    std::task::Poll::Ready(())
                } else {
                    yielded = true;
                    cx.waker().wake_by_ref();
                    std::task::Poll::Pending
                }
            })
            .await;
            assert_ne!(
                worker, caller,
                "{command} must run on a distinct blocking worker"
            );
            release_tx.send(()).unwrap();
            assert!(
                matches!(future.await, Err(error) if error.starts_with(&format!("{command}_task_failed:"))),
                "{command} must map a panicked worker to the display-only task-failed error"
            );
        });
    }

    async fn start_watcher(app: TestApp, vault_path: String) -> Result<(), String> {
        ipc::start_inbox_watcher(app.clone(), app.state(), vault_path).await
    }

    async fn stop_watcher(app: TestApp) -> Result<(), String> {
        ipc::stop_inbox_watcher(app.state()).await
    }

    #[test]
    fn phase08_19_inbox_each_wrapper_yields_same_poll_and_maps_join_failure() {
        for command in ["start_inbox_watcher", "stop_inbox_watcher"] {
            let app = mock_app();
            let app = app.handle().clone();
            let app_for_call = app.clone();
            let future = async move {
                if command == "start_inbox_watcher" {
                    start_watcher(app_for_call, "/phase08-19-missing-vault".to_string())
                        .await
                        .map(|_| String::new())
                } else {
                    stop_watcher(app_for_call).await.map(|_| String::new())
                }
            };
            boundary(command, &app, future);
        }
    }

    #[test]
    fn phase08_19_inbox_real_fixture_results_and_legacy_rejections() {
        let app = mock_app();
        let app = app.handle().clone();
        let vault = vault_with_drop();
        let vault_path = vault.path().to_path_buf().to_string_lossy().into_owned();

        run(stop_watcher(app.clone())).unwrap();
        run(start_watcher(app.clone(), vault_path.clone())).unwrap();
        run(start_watcher(app.clone(), vault_path.clone())).unwrap();
        run(stop_watcher(app.clone())).unwrap();

        let empty = tempfile::tempdir().unwrap();
        let err = run(start_watcher(
            app.clone(),
            empty.path().to_path_buf().to_string_lossy().into_owned(),
        ))
        .unwrap_err();
        assert!(
            err.contains("No configured inbox drop or pending directories exist yet."),
            "legacy rejection string unchanged, got: {err}"
        );
        let file = tempfile::NamedTempFile::new().unwrap();
        let err = run(start_watcher(
            app.clone(),
            file.path().to_path_buf().to_string_lossy().into_owned(),
        ))
        .unwrap_err();
        assert!(
            err.contains("Vault path is not a directory"),
            "file vault keeps the typed rejection, got: {err}"
        );
        let err = run(start_watcher(app, "/phase08-19-missing-vault".to_string())).unwrap_err();
        assert!(
            err.contains("Vault path is not a directory"),
            "missing vault keeps the typed rejection, got: {err}"
        );
    }

    #[test]
    fn phase08_19_inbox_blocked_start_still_allows_stop_and_replace() {
        let app = mock_app();
        let app = app.handle().clone();
        let vault = vault_with_drop();
        let vault_path = vault.path().to_path_buf().to_string_lossy().into_owned();

        let (entered_tx, entered_rx) = mpsc::channel::<std::thread::ThreadId>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let id = NEXT_HOOK.fetch_add(1, Ordering::SeqCst);
        let callback: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = entered_tx.send(std::thread::current().id());
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        });
        super::phase08_19_stage::register(
            id,
            "start_inbox_watcher",
            app.state::<InboxWatcherState>().inner(),
            callback,
        );
        let _guard = StageGuard(id);

        let start_app = app.clone();
        let (start_tx, start_rx) = mpsc::channel();
        let starter = std::thread::spawn(move || {
            let _ = start_tx.send(run(start_watcher(start_app, vault_path)));
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        run(stop_watcher(app.clone())).unwrap();
        release_tx.send(()).unwrap();
        start_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        starter.join().unwrap();
        run(stop_watcher(app)).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tauri::Listener;

    fn workspace() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("workspace.config.yaml"),
            r#"inbox:
  root: inbox
  schema_version: 1
  channels:
    incoming:
      provider: local
      kind: file
      drop_paths: [drop/incoming]
      dedupe: sha256
"#,
        )
        .unwrap();
        fs::create_dir_all(temp.path().join("inbox/items/pending")).unwrap();
        fs::create_dir_all(temp.path().join("inbox/drop/incoming")).unwrap();
        temp
    }

    // Listen before publishing. Both files must arrive in the first debounce
    // batch. The timeout also allows for delivery by the OS watcher.
    fn published_batch(work: &Path, publish: impl FnOnce()) -> serde_json::Value {
        let app = tauri::test::mock_app();
        let state = InboxWatcherState::default();
        let (tx, rx) = mpsc::channel();
        app.listen("inbox://file_events", move |event| {
            let _ = tx.send(event.payload().to_string());
        });
        let vault = work.to_string_lossy().into_owned();
        start_inbox_watcher(app.handle().clone(), &state, vault.clone()).unwrap();
        publish();
        let first = rx.recv_timeout(Duration::from_secs(5));
        stop_inbox_watcher(&state).unwrap();
        let batch: serde_json::Value =
            serde_json::from_str(&first.expect("missing inbox batch")).unwrap();
        assert_eq!(batch["vaultPath"], vault);
        batch
    }

    fn assert_item_batch(work: &Path, item: &Path, batch: &serde_json::Value) {
        let events = batch["events"].as_array().unwrap();
        for file in ["manifest.yaml", "raw/note.txt"] {
            let path = item.join(file);
            assert!(
                events.iter().any(|event| {
                    event["kind"] == "added"
                        && event["absPath"] == path.to_string_lossy().as_ref()
                        && event["relPath"]
                            == path.strip_prefix(work).unwrap().to_string_lossy().as_ref()
                        && event["source"] == item.file_name().unwrap().to_str().unwrap()
                }),
                "missing {file} in {events:?}"
            );
        }
    }

    fn assert_directory_publish(root: &str) {
        let temp = workspace();
        let work = temp.path().canonicalize().unwrap();
        let staged = work.join("staging");
        fs::create_dir_all(staged.join("raw")).unwrap();
        fs::write(staged.join("manifest.yaml"), "fixture").unwrap();
        fs::write(staged.join("raw/note.txt"), "note").unwrap();
        let item = work.join(root).join("item");
        let batch = published_batch(&work, || fs::rename(staged, &item).unwrap());
        assert_item_batch(&work, &item, &batch);
    }

    #[test]
    fn rename_into_pending_emits_one_batch_for_the_item_files() {
        assert_directory_publish("inbox/items/pending");
    }

    #[test]
    fn rename_into_drop_emits_one_batch_for_the_item_files() {
        assert_directory_publish("inbox/drop/incoming");
    }

    #[test]
    #[ignore = "requires ACHAN_BIN pointing to the released achan CLI"]
    fn achan_import_emits_pending_batch() {
        let temp = workspace();
        let work = temp.path().canonicalize().unwrap();
        let input = work.join("note.txt");
        fs::write(&input, "synthetic inbox import").unwrap();
        let batch = published_batch(&work, || {
            let result =
                std::process::Command::new(std::env::var_os("ACHAN_BIN").expect("set ACHAN_BIN"))
                    .current_dir(&work)
                    .arg("--workspace")
                    .arg(&work)
                    .args(["drop", "import"])
                    .arg(&input)
                    .args(["--channel", "incoming", "--json"])
                    .output()
                    .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(report["outcome"], "imported");
        });
        let pending = work.join("inbox/items/pending");
        let items: Vec<_> = fs::read_dir(pending)
            .unwrap()
            .map(|item| item.unwrap().path())
            .collect();
        assert_eq!(items.len(), 1);
        assert_item_batch(&work, &items[0], &batch);
    }

    fn collect(work: &Path, root: &Path, event: Event) -> Vec<InboxFileEvent> {
        let (tx, rx) = mpsc::channel();
        forward_event(event, &[WatchRoot::new(root.to_path_buf())], work, &tx);
        rx.try_iter().collect()
    }

    #[test]
    fn moved_drop_prunes_generated_subtrees_and_stays_under_the_matched_root() {
        use notify::event::{ModifyKind, RenameMode};
        let temp = workspace();
        let work = temp.path();
        // The configured root itself is allowed to have a generated name.
        let root = work.join("inbox/drop/build");
        fs::create_dir(&root).unwrap();
        let stage = work.join("outside");
        fs::create_dir_all(stage.join("nested/dist")).unwrap();
        fs::write(stage.join("nested/dist/ignored"), "").unwrap();
        fs::write(stage.join("nested/report"), "").unwrap();
        let item = root.join("bundle");
        fs::rename(&stage, &item).unwrap();
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("external"), "").unwrap();
        let event = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
            .add_path(stage)
            .add_path(item.clone())
            .add_path(root.join("../../../outside"))
            .add_path(item.join("nested/dist"))
            .add_path(root.clone());
        let events = collect(work, &root, event);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].abs_path,
            item.join("nested/report").to_string_lossy()
        );
        assert_eq!(events[0].source, "bundle");
        assert_eq!(events[0].kind, "added");
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_watch_root_accepts_file_events_and_directory_moves() {
        use notify::event::{CreateKind, ModifyKind, RenameMode};
        use std::os::unix::fs::symlink;

        for configured in ["inbox/drop/incoming", "inbox/items/pending"] {
            let temp = workspace();
            let work = temp.path();
            let root = work.join(configured);
            let backing = work.join("backing");
            fs::rename(&root, &backing).unwrap();
            symlink(&backing, &root).unwrap();

            let file = root.join("note.txt");
            fs::write(&file, "note").unwrap();
            for (kind, expected) in [
                (EventKind::Create(CreateKind::File), "added"),
                (EventKind::Modify(ModifyKind::Any), "modified"),
            ] {
                let events = collect(work, &root, Event::new(kind).add_path(file.clone()));
                assert_eq!(events.len(), 1, "{configured} {expected}");
                assert_eq!(events[0].kind, expected);
                assert_eq!(events[0].abs_path, file.to_string_lossy());
            }

            let stage = work.join("stage");
            fs::create_dir(&stage).unwrap();
            fs::write(stage.join("report"), "item").unwrap();
            symlink(&file, stage.join("alias")).unwrap();
            let item = root.join("bundle");
            fs::rename(&stage, &item).unwrap();
            let event = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
                .add_path(stage)
                .add_path(item.clone());
            let events = collect(work, &root, event);
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].kind, "added");
            assert_eq!(events[0].abs_path, item.join("report").to_string_lossy());
        }
    }

    #[cfg(unix)]
    #[test]
    fn canonical_events_preserve_symlinked_drop_pending_and_vault_paths() {
        use notify::event::{CreateKind, ModifyKind, RemoveKind, RenameMode};
        use std::os::unix::fs::symlink;

        for (configured, link_vault) in [
            ("inbox/drop/incoming", false),
            ("inbox/items/pending", false),
            ("inbox/drop/incoming", true),
            ("inbox/items/pending", true),
        ] {
            let temp = workspace();
            let links = tempfile::tempdir().unwrap();
            let work = if link_vault {
                let alias = links.path().join("vault");
                symlink(temp.path(), &alias).unwrap();
                alias
            } else {
                let root = temp.path().join(configured);
                let backing = links.path().join("backing");
                fs::rename(&root, &backing).unwrap();
                symlink(backing, root).unwrap();
                temp.path().to_path_buf()
            };
            let root = work.join(configured);
            let real = root.canonicalize().unwrap();
            assert_ne!(real, root);
            let check = |event, expected, name: &str| {
                let events = collect(&work, &root, event);
                assert_eq!(
                    events.len(),
                    1,
                    "{configured} vault link={link_vault} {name}"
                );
                let file = root.join("item").join(name);
                assert_eq!(events[0].kind, expected);
                assert_eq!(events[0].vault_path, work.to_string_lossy());
                assert_eq!(events[0].abs_path, file.to_string_lossy());
                assert_eq!(
                    events[0].rel_path,
                    file.strip_prefix(&work).unwrap().to_string_lossy()
                );
                assert_eq!(events[0].source, "item");
            };

            let stage = work.join("stage");
            fs::create_dir(&stage).unwrap();
            fs::write(stage.join("note"), "fixture").unwrap();
            symlink(&work, stage.join("link")).unwrap();
            let item = real.join("item");
            fs::rename(&stage, &item).unwrap();
            let moved = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
                .add_path(stage)
                .add_path(item.clone());
            check(moved, "added", "note");
            let file = item.join("file");
            fs::write(&file, "test").unwrap();
            let added = Event::new(EventKind::Create(CreateKind::File))
                .add_path(item.join("link/workspace.config.yaml"))
                .add_path(file.clone());
            check(added, "added", "file");
            check(
                Event::new(EventKind::Modify(ModifyKind::Any)).add_path(file.clone()),
                "modified",
                "file",
            );
            fs::remove_file(&file).unwrap();
            check(
                Event::new(EventKind::Remove(RemoveKind::File)).add_path(file),
                "removed",
                "file",
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn canonical_removal_uses_the_root_captured_before_the_link_disappeared() {
        let temp = workspace();
        let work = temp.path();
        let alias = work.join("incoming");
        let real = work.join("inbox/drop/incoming").canonicalize().unwrap();
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        let roots = [WatchRoot::new(alias.clone())];
        fs::remove_file(&alias).unwrap();
        let (tx, rx) = mpsc::channel();
        let removed =
            Event::new(EventKind::Remove(notify::event::RemoveKind::Folder)).add_path(real);
        forward_event(removed, &roots, work, &tx);
        let event = rx.try_recv().unwrap();
        assert_eq!(event.abs_path, alias.to_string_lossy());
        assert_eq!(event.rel_path, "incoming");
    }

    #[cfg(unix)]
    #[test]
    fn lexical_root_wins_over_an_earlier_alias_of_its_parent() {
        let temp = workspace();
        let work = temp.path().canonicalize().unwrap();
        let alias = work.join("alias");
        std::os::unix::fs::symlink(work.join("inbox"), &alias).unwrap();
        let root = work.join("inbox/drop/incoming");
        let file = root.join("note");
        let roots = [WatchRoot::new(alias), WatchRoot::new(root.clone())];
        assert_eq!(
            match_root(&roots, file.clone()),
            Some((root.as_path(), file))
        );
    }

    #[test]
    fn unavailable_root_still_matches_lexical_removals() {
        let temp = workspace();
        let root = temp.path().join("gone");
        let file = root.join("note");
        let event =
            Event::new(EventKind::Remove(notify::event::RemoveKind::File)).add_path(file.clone());
        let events = collect(temp.path(), &root, event);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].abs_path, file.to_string_lossy());
        assert_eq!(events[0].kind, "removed");
    }

    #[cfg(unix)]
    #[test]
    fn directory_events_do_not_follow_symlinks_even_on_direct_notifications() {
        use std::os::unix::fs::symlink;
        let temp = workspace();
        let work = temp.path();
        let root = work.join("inbox/drop/incoming");
        let stage = work.join("stage");
        let outside = work.join("outside");
        fs::create_dir(&stage).unwrap();
        fs::create_dir_all(outside.join("folder")).unwrap();
        fs::write(outside.join("folder/secret"), "").unwrap();
        fs::write(stage.join("report"), "").unwrap();
        symlink(&outside, stage.join("link")).unwrap();
        symlink(outside.join("folder/secret"), stage.join("alias")).unwrap();
        let item = root.join("bundle");
        fs::rename(stage, &item).unwrap();
        let event = Event::new(EventKind::Create(notify::event::CreateKind::Folder))
            .add_path(item.clone())
            .add_path(item.join("link"))
            .add_path(item.join("link/folder"))
            .add_path(item.join("link/folder/secret"))
            .add_path(item.join("alias"));
        let events = collect(work, &root, event);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].abs_path, item.join("report").to_string_lossy());
    }

    #[test]
    fn directory_walk_limits_depth_and_file_count() {
        let temp = workspace();
        let work = temp.path();
        let root = work.join("inbox/drop/incoming");
        let dir = root.join("item");
        let mut nested = dir.clone();
        for _ in 1..MAX_DIRECTORY_DEPTH {
            nested.push("d");
        }
        fs::create_dir_all(nested.join("deeper")).unwrap();
        fs::write(nested.join("visible"), "").unwrap();
        fs::write(nested.join("deeper/ignored"), "").unwrap();
        let added =
            Event::new(EventKind::Create(notify::event::CreateKind::Folder)).add_path(dir.clone());
        let events = collect(work, &root, added.clone());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].abs_path, nested.join("visible").to_string_lossy());
        for i in 0..=MAX_DIRECTORY_FILES {
            fs::write(dir.join(i.to_string()), "").unwrap();
        }
        assert_eq!(collect(work, &root, added).len(), MAX_DIRECTORY_FILES);
    }

    #[test]
    fn regular_files_keep_their_kind_and_removals_need_no_metadata() {
        use notify::event::{CreateKind, ModifyKind, RemoveKind};
        let temp = workspace();
        let work = temp.path();
        let root = work.join("inbox/drop/incoming");
        let file = root.join("note.txt");
        fs::write(&file, "note").unwrap();
        for (kind, expected) in [
            (EventKind::Create(CreateKind::File), "added"),
            (EventKind::Modify(ModifyKind::Any), "modified"),
            (EventKind::Remove(RemoveKind::File), "removed"),
        ] {
            if expected == "removed" {
                fs::remove_file(&file).unwrap();
            }
            let events = collect(work, &root, Event::new(kind).add_path(file.clone()));
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].kind, expected);
            assert_eq!(events[0].source, "note.txt");
        }
    }

    fn event(abs_path: &str, kind: &str) -> InboxFileEvent {
        InboxFileEvent {
            vault_path: "/v".to_string(),
            abs_path: abs_path.to_string(),
            rel_path: format!("inbox/downloads/gmail/{abs_path}"),
            source: "gmail".to_string(),
            kind: kind.to_string(),
        }
    }

    #[test]
    fn payload_shape_serializes_to_camelcase() {
        let payload = InboxFileEvent {
            vault_path: "/v".to_string(),
            abs_path: "/v/inbox/downloads/gmail/x.pdf".to_string(),
            rel_path: "inbox/downloads/gmail/x.pdf".to_string(),
            source: "gmail".to_string(),
            kind: "added".to_string(),
        };
        let json = serde_json::to_string(&payload).unwrap();
        assert!(json.contains("\"vaultPath\""));
        assert!(json.contains("\"absPath\""));
        assert!(json.contains("\"relPath\""));
        assert!(json.contains("\"source\":\"gmail\""));
        assert!(json.contains("\"kind\":\"added\""));
    }

    #[test]
    fn batch_payload_serializes_events_under_vault_path() {
        let batch = InboxFileEventsBatch {
            vault_path: "/v".to_string(),
            events: vec![event("a.pdf", "added"), event("b.pdf", "modified")],
        };
        let json = serde_json::to_string(&batch).unwrap();
        assert!(json.contains("\"vaultPath\":\"/v\""));
        assert!(json.contains("\"events\":["));
        assert!(json.contains("\"absPath\":\"a.pdf\""));
    }

    #[test]
    fn dedup_events_drops_consecutive_path_kind_duplicates() {
        let events = vec![
            event("a.pdf", "modified"),
            event("a.pdf", "modified"),
            event("b.pdf", "modified"),
            event("b.pdf", "removed"),
            event("a.pdf", "modified"),
        ];
        let deduped = dedup_events(events);
        let summary: Vec<(&str, &str)> = deduped
            .iter()
            .map(|event| (event.abs_path.as_str(), event.kind.as_str()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("a.pdf", "modified"),
                ("b.pdf", "modified"),
                ("b.pdf", "removed"),
                ("a.pdf", "modified"),
            ]
        );
    }

    #[test]
    fn dedup_events_keeps_distinct_kinds_of_the_same_path() {
        let deduped = dedup_events(vec![event("a.pdf", "added"), event("a.pdf", "removed")]);
        assert_eq!(deduped.len(), 2);
    }

    #[test]
    fn callback_prunes_generated_dir_paths_via_shared_predicate() {
        // Both direct notifications and directory walks share one root-relative check.
        let source = include_str!("inbox_watcher.rs");
        let needle = concat!("is_under_generated_", "dir");
        assert_eq!(
            source.matches(needle).count(),
            1,
            "callback must reference the SSOT predicate exactly once"
        );
    }
}
