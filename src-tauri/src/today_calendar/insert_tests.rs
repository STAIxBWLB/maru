//! #788: an insert whose result is unknown is never sent again by itself.
use super::tests::{block, open_with_plan, plan_item, select, write_fake_gws};
use super::*;
use crate::atomic_file::PathTransactionTestHook;
use crate::today::{DailyPlanItem, DailyPlanV1};
use crate::today_store::{today_mutate, today_open};

const DAY: &str = "2026-07-21";
const NOW: &str = "2026-07-21T09:00:00+09:00";
const CREATED: &str = "echo '{\"id\":\"evt-1\"}'";
const LOST: &str = "echo '{\"error\":{\"code\":500,\"message\":\"HTTP request failed\",\"reason\":\"internalError\"}}'\nexit 5";
/// The npm launcher ends like this when gws itself was killed.
const BANNER_ONLY: &str = "echo 'Using keyring backend: keyring' >&2\nexit 1";

/// Every call adds a log line. `hold` waits until the test writes `release`.
struct Gws {
    bin: PathBuf,
    log: PathBuf,
    release: PathBuf,
}

impl Gws {
    fn new(tmp: &tempfile::TempDir, ending: &str, hold: bool) -> Self {
        let log = tmp.path().join("insert.log");
        let release = tmp.path().join("release");
        let wait = if hold {
            format!(
                "n=0; while [ ! -f '{}' ]; do n=$((n + 1)); [ $n -ge 500 ] && exit 91; sleep 0.01; done",
                release.display()
            )
        } else {
            String::new()
        };
        let body = format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\n{wait}\n{ending}\n",
            log.display()
        );
        Self {
            bin: write_fake_gws(tmp.path(), "gws-insert", &body),
            log,
            release,
        }
    }

    fn sent(&self) -> usize {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn wait_sent(&self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.sent() == 0 {
            assert!(std::time::Instant::now() < deadline, "the insert started");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

fn work(tmp: &tempfile::TempDir) -> String {
    tmp.path().to_string_lossy().to_string()
}

fn ten_to_eleven(id: &str) -> DailyPlanItem {
    plan_item(
        id,
        Some(block(
            "2026-07-21T10:00:00+09:00",
            "2026-07-21T11:00:00+09:00",
        )),
    )
}

fn selected(tmp: &tempfile::TempDir) -> TodaySnapshot {
    let opened = open_with_plan(tmp, vec![ten_to_eleven("a")]);
    select(tmp, &opened, "a", true).unwrap()
}

/// The button on an unconfirmed item: "I checked, clear this".
fn clear(tmp: &tempfile::TempDir, snapshot: &TodaySnapshot) -> TodaySnapshot {
    let mutation = TodayMutation::SetCalendarSync {
        item_ref: PlanItemRef::Task {
            task_id: "a".into(),
        },
        selected: false,
        destination: None,
        confirmed: true,
    };
    mutate(tmp, snapshot, mutation)
}

fn open(tmp: &tempfile::TempDir) -> TodaySnapshot {
    today_open(
        work(tmp),
        NOW.into(),
        "Asia/Seoul".into(),
        "03:30".into(),
        "21:30".into(),
    )
    .unwrap()
}

fn publish(
    tmp: &tempfile::TempDir,
    snapshot: &TodaySnapshot,
    gws: &Gws,
) -> Result<CalendarPublishOutcome, IpcError> {
    today_calendar_publish(
        work(tmp),
        DAY.into(),
        snapshot.revision.clone(),
        None,
        Some(gws.bin.to_string_lossy().to_string()),
        NOW.into(),
    )
}

fn mutate(
    tmp: &tempfile::TempDir,
    snapshot: &TodaySnapshot,
    mutation: TodayMutation,
) -> TodaySnapshot {
    today_mutate(work(tmp), DAY.into(), snapshot.revision.clone(), mutation).unwrap()
}

fn replan(
    tmp: &tempfile::TempDir,
    snapshot: &TodaySnapshot,
    top: Vec<DailyPlanItem>,
) -> TodaySnapshot {
    let plan = DailyPlanV1 {
        logical_day: DAY.into(),
        input_revision: snapshot.revision.clone(),
        top,
        flexible: vec![],
        overflow: vec![],
        reasons: vec![],
        warnings: vec![],
    };
    mutate(tmp, snapshot, TodayMutation::SetPlan { plan })
}

fn item(snapshot: &TodaySnapshot) -> &DailyPlanItem {
    &snapshot.plan.as_ref().unwrap().top[0]
}

fn assert_published(snapshot: &TodaySnapshot) {
    let item = item(snapshot);
    assert_eq!(item.calendar_sync.status, CalendarSyncStatus::Synced);
    assert_eq!(item.calendar_sync.event_id.as_deref(), Some("evt-1"));
    assert_eq!(item.proposed_block, ten_to_eleven("a").proposed_block);
}

/// The item says the result is unknown, shows what was sent, cannot be
/// selected again and is not sent by another publish.
fn assert_held(tmp: &tempfile::TempDir, snapshot: &TodaySnapshot, gws: &Gws) {
    let held = item(snapshot);
    assert_eq!(held.calendar_sync.status, CalendarSyncStatus::Error);
    let message = held.calendar_sync.message.as_deref().unwrap();
    assert!(
        message.starts_with("provider_outcome_unknown:"),
        "{message}"
    );
    assert!(message.contains("Google Calendar"), "{message}");
    assert_eq!(held.proposed_block, ten_to_eleven("a").proposed_block);
    let refused = select(tmp, snapshot, "a", true).unwrap_err();
    assert!(
        refused.message.contains("Check it there"),
        "{}",
        refused.message
    );
    let outcome = publish(tmp, snapshot, gws).unwrap();
    assert_eq!((outcome.published, outcome.failed), (0, 0));
    assert_eq!(gws.sent(), 1);
}

/// Run a publish, change the plan while the insert is on its way, then let
/// Google answer. The stale publish reports a conflict.
fn change_during_insert(
    tmp: &tempfile::TempDir,
    snapshot: &TodaySnapshot,
    gws: &Gws,
    change: impl FnOnce() -> TodaySnapshot,
) -> TodaySnapshot {
    std::thread::scope(|scope| {
        let running = scope.spawn(|| publish(tmp, snapshot, gws));
        gws.wait_sent();
        let changed = change();
        fs::write(&gws.release, "").unwrap();
        let conflict = running.join().unwrap().unwrap_err();
        assert_eq!(conflict.code, crate::ipc_error::TODAY_CONFLICT);
        changed
    })
}

fn listed(snapshot: &TodaySnapshot) -> Vec<String> {
    serde_json::to_value(snapshot).unwrap()["unconfirmedEvents"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|event| event["title"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn an_insert_without_a_clear_result_is_sent_once_across_two_publishes() {
    for ending in [
        BANNER_ONLY,
        LOST,
        "kill -9 $$",
        "exit 0",
        "echo '{}'",
        "echo '{\"id\":\"  \"}'",
        "echo 'network unreachable' >&2; exit 1",
        "echo '{\"error\":{\"code\":408,\"message\":\"Request Timeout\"}}'; exit 1",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let gws = Gws::new(&tmp, ending, false);
        let outcome = publish(&tmp, &selected(&tmp), &gws).unwrap();
        assert_eq!((outcome.published, outcome.blocked), (0, false), "{ending}");
        assert_held(&tmp, &outcome.snapshot, &gws);
        assert_held(&tmp, &open(&tmp), &gws);
    }
}

#[test]
fn an_insert_google_refused_or_never_got_can_be_published_again() {
    for ending in [
        LOST.replace("HTTP request failed", "client error (Connect)"),
        "echo '{\"error\":{\"code\":404,\"message\":\"Not Found\"}}'; exit 1".to_string(),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let gws = Gws::new(&tmp, &ending, false);
        let mut snapshot = publish(&tmp, &selected(&tmp), &gws).unwrap().snapshot;
        if item(&snapshot).calendar_sync.status == CalendarSyncStatus::Error {
            snapshot = select(&tmp, &snapshot, "a", true).unwrap();
        }
        publish(&tmp, &snapshot, &gws).unwrap();
        assert_eq!(gws.sent(), 2, "{ending}");
    }
}

#[test]
fn a_crash_between_the_reply_and_the_snapshot_is_held_and_not_sent_again() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, CREATED, false);
    let snapshot = selected(&tmp);
    {
        let _crash = PathTransactionTestHook::new(
            tmp.path().canonicalize().unwrap().join(".maru/today"),
            "calendar-local-commit",
            || panic!("the app ended here"),
        );
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| publish(
                &tmp, &snapshot, &gws
            )))
            .is_err()
        );
    }
    assert_eq!(gws.sent(), 1);
    // Publishing straight away, and after the day was opened again.
    let outcome = publish(&tmp, &snapshot, &gws).unwrap();
    assert_held(&tmp, &outcome.snapshot, &gws);
    assert_held(&tmp, &open(&tmp), &gws);
}

#[test]
fn a_plan_change_during_the_insert_keeps_the_created_event() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, CREATED, true);
    let snapshot = selected(&tmp);
    change_during_insert(&tmp, &snapshot, &gws, || {
        let moved = plan_item(
            "a",
            Some(block(
                "2026-07-21T14:00:00+09:00",
                "2026-07-21T15:00:00+09:00",
            )),
        );
        replan(&tmp, &snapshot, vec![moved])
    });
    let again = select(&tmp, &open(&tmp), "a", true).unwrap();
    assert_published(&again);
    publish(&tmp, &again, &gws).unwrap();
    assert_eq!(gws.sent(), 1);
}

#[test]
fn a_plan_change_during_an_insert_with_a_lost_reply_keeps_the_block_and_the_hold() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, LOST, true);
    let snapshot = selected(&tmp);
    change_during_insert(&tmp, &snapshot, &gws, || {
        replan(&tmp, &snapshot, vec![plan_item("a", None)])
    });
    assert_held(&tmp, &open(&tmp), &gws);
}

#[test]
fn an_item_removed_during_the_insert_is_published_after_undo() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, CREATED, true);
    let snapshot = selected(&tmp);
    let without = change_during_insert(&tmp, &snapshot, &gws, || replan(&tmp, &snapshot, vec![]));
    let restored = mutate(&tmp, &without, TodayMutation::Undo);
    assert_published(&restored);
    publish(&tmp, &restored, &gws).unwrap();
    assert_eq!(gws.sent(), 1);
}

#[test]
fn undo_after_a_publish_does_not_offer_the_event_again() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, CREATED, false);
    let outcome = publish(&tmp, &selected(&tmp), &gws).unwrap();
    assert_eq!(outcome.published, 1);
    let undone = mutate(&tmp, &outcome.snapshot, TodayMutation::Undo);
    assert_published(&undone);
    publish(&tmp, &undone, &gws).unwrap();
    assert_eq!(gws.sent(), 1);
}

#[test]
fn a_held_event_is_released_only_when_the_person_clears_it() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, LOST, false);
    let mut snapshot = publish(&tmp, &selected(&tmp), &gws).unwrap().snapshot;
    assert_held(&tmp, &snapshot, &gws);
    snapshot = mutate(&tmp, &snapshot, TodayMutation::Undo);
    assert_held(&tmp, &snapshot, &gws);
    snapshot = replan(&tmp, &snapshot, vec![plan_item("a", None)]);
    assert_held(&tmp, &snapshot, &gws);

    // Out of the plan it stays listed, and comes back held.
    snapshot = replan(&tmp, &snapshot, vec![]);
    assert_eq!(listed(&snapshot), ["Ship a"]);
    assert_eq!(listed(&open(&tmp)), ["Ship a"]);
    snapshot = replan(&tmp, &snapshot, vec![ten_to_eleven("a")]);
    assert!(listed(&snapshot).is_empty());
    assert_held(&tmp, &snapshot, &gws);

    // Undoing the clear holds it again. Clearing it lets it be published.
    snapshot = clear(&tmp, &snapshot);
    assert_eq!(item(&snapshot).calendar_sync, CalendarSyncState::none());
    snapshot = mutate(&tmp, &snapshot, TodayMutation::Undo);
    assert_held(&tmp, &snapshot, &gws);
    snapshot = clear(&tmp, &snapshot);
    snapshot = select(&tmp, &snapshot, "a", true).unwrap();
    publish(&tmp, &snapshot, &gws).unwrap();
    assert_eq!(gws.sent(), 2);
}

#[test]
fn a_held_event_no_plan_item_shows_can_be_cleared() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, LOST, false);
    let held = publish(&tmp, &selected(&tmp), &gws).unwrap().snapshot;
    let without = replan(&tmp, &held, vec![]);
    assert_eq!(listed(&without), ["Ship a"]);
    let cleared = clear(&tmp, &without);
    assert!(listed(&cleared).is_empty());
    assert!(listed(&open(&tmp)).is_empty());
}

#[test]
fn a_published_event_cleared_on_purpose_can_be_published_again() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, CREATED, false);
    let published = publish(&tmp, &selected(&tmp), &gws).unwrap().snapshot;
    let cleared = clear(&tmp, &published);
    let again = select(&tmp, &cleared, "a", true).unwrap();
    assert_eq!(publish(&tmp, &again, &gws).unwrap().published, 1);
    assert_eq!(gws.sent(), 2);
}

#[test]
fn an_unreadable_insert_file_stops_the_publish_and_names_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, CREATED, false);
    let snapshot = selected(&tmp);
    fs::write(
        tmp.path().join(".maru/today/2026-07-21.inserts.json"),
        "{ not json",
    )
    .unwrap();
    assert_eq!(open(&tmp).revision, snapshot.revision);
    let refused = publish(&tmp, &snapshot, &gws).unwrap_err();
    assert!(
        refused
            .message
            .contains(".maru/today/2026-07-21.inserts.json"),
        "{}",
        refused.message
    );
    assert_eq!(gws.sent(), 0);
}

#[test]
fn a_capture_that_became_a_task_keeps_its_held_event() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, LOST, false);
    let capture = PlanItemRef::Capture {
        capture_id: "cap-1".into(),
    };
    let mut from_capture = ten_to_eleven("a");
    from_capture.item_ref = capture.clone();
    let opened = open_with_plan(&tmp, vec![from_capture]);
    let chosen = task_calendar_set_sync(
        work(&tmp),
        DAY.into(),
        opened.revision,
        capture,
        true,
        Some("cal-1".into()),
    )
    .unwrap();
    let mut stored = publish(&tmp, &chosen, &gws).unwrap().snapshot;
    // What Finish setup leaves behind, and a plan that selects the new task.
    stored.capture_decisions.insert(
        "cap-1".into(),
        serde_json::from_value(json!({"decision": "materialized", "taskId": "a"})).unwrap(),
    );
    let mut task = ten_to_eleven("a");
    task.calendar_sync = CalendarSyncState::selected(Some("cal-1".into()));
    stored.plan.as_mut().unwrap().top = vec![task];
    persist_snapshot(tmp.path(), &mut stored).unwrap();
    assert_held(&tmp, &open(&tmp), &gws);
}

#[test]
fn a_replayed_preparation_still_lists_a_held_event() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, LOST, false);
    let held = publish(&tmp, &selected(&tmp), &gws).unwrap().snapshot;
    let empty = replan(&tmp, &held, vec![]);
    let request = crate::today::TodayFinalizeSetupRequest {
        logical_day: DAY.into(),
        expected_revision: empty.revision.clone(),
        idempotency_key: "finish-held".into(),
        action: crate::today::TodayFinalizeAction::Confirm,
        plan: empty.plan.clone(),
        captures: vec![],
        unresolved_policy: crate::today::UnresolvedPolicy::KeepLater,
    };
    let finish = || crate::today_store::today_finalize_setup(work(&tmp), request.clone()).unwrap();
    assert_eq!(listed(&finish().snapshot).len(), 1);
    let replay = finish();
    assert!(replay.replayed);
    assert_eq!(listed(&replay.snapshot).len(), 1);
}

#[test]
fn taking_an_item_out_of_the_queue_does_not_forget_the_event_it_sent() {
    for ending in [CREATED, LOST] {
        let tmp = tempfile::tempdir().unwrap();
        let gws = Gws::new(&tmp, ending, false);
        let before = selected(&tmp);
        let state = tmp.path().join(".maru/today/2026-07-21.json");
        let stored = fs::read(&state).unwrap();
        publish(&tmp, &before, &gws).unwrap();
        // The entry was saved and the plan was not. The screen still offers
        // the item as selected.
        fs::write(&state, stored).unwrap();

        let removed = select(&tmp, &before, "a", false).unwrap();
        if ending == CREATED {
            assert_published(&removed);
            assert_published(&open(&tmp));
            let again = select(&tmp, &removed, "a", true).unwrap();
            assert_published(&again);
            publish(&tmp, &again, &gws).unwrap();
        } else {
            assert_held(&tmp, &removed, &gws);
            assert_held(&tmp, &open(&tmp), &gws);
        }
        assert_eq!(gws.sent(), 1, "{ending}");
    }
}

#[test]
fn a_day_that_is_built_again_lists_its_held_event() {
    let tmp = tempfile::tempdir().unwrap();
    let gws = Gws::new(&tmp, LOST, false);
    publish(&tmp, &selected(&tmp), &gws).unwrap();
    fs::remove_file(tmp.path().join(".maru/today/2026-07-21.json")).unwrap();
    fs::remove_dir_all(tmp.path().join(".maru/today/revisions")).unwrap();
    assert_eq!(listed(&open(&tmp)), ["Ship a"]);
}
