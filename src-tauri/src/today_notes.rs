//! Which note a plan item or a completed row of Today means. The screens show
//! this answer and do not look for a note themselves.
//!
//! An item names its note by `taskId` or by path. A path counts together with
//! the moves the event log has for it, never for a later note at the old path.
//! Where the log or the notes do not settle it, the answer is `uncertain`.

use crate::tasks::{
    scan_task_notes, string_field, task_status, TaskBucket, TaskNoteRow, TaskStatus,
};
use crate::today::{parse_timezone, CarryoverRef, PlanItemRef, TaskEvent, TodaySnapshot};
use crate::today_outbox::may_be_same_note;
use crate::today_store::{event_day, load_snapshot, read_events_since};
use crate::vault::normalize_existing_dir;
use chrono::DateTime;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayNote {
    #[serde(flatten)]
    pub row: TaskNoteRow,
    pub status: TaskStatus,
    /// Where the note was before its logged moves, without a path that another
    /// note has now. A request that waits can still name one of them.
    pub earlier_paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TodayItemState {
    Open,
    /// Done or cancelled.
    Closed,
    Missing,
    Uncertain,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UncertainReason {
    /// More than one note has the `taskId`.
    DuplicateTaskId,
    /// The event log could not be read, see `log_error`.
    LogUnreadable,
    /// The note may have moved without an event.
    MoveNotLogged,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayItemNote {
    pub state: TodayItemState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<UncertainReason>,
    /// Only with `open` and `closed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<TodayNote>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletedToday {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    /// Absent when the completed note is gone, for example to the trash.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<TodayNote>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayNotes {
    pub logical_day: String,
    pub completed: Vec<CompletedToday>,
    /// By the id in the item: a `taskId` or a path.
    pub items: BTreeMap<String, TodayItemNote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_error: Option<String>,
}

/// One event that says where a note went.
struct Move {
    day: String,
    ts: String,
    completed: bool,
    /// The `taskId` or the path the screen used.
    key: Option<String>,
    /// Absent in an older event that names the note by its `taskId`.
    from: Option<String>,
    /// Absent when the note went to the trash.
    to: Option<String>,
    title: Option<String>,
}

fn is_path(id: &str) -> bool {
    id.contains('/')
}

fn move_of(event: &TaskEvent) -> Option<Move> {
    let text = |key: &str| string_field(&event.payload, key);
    let (from, to) = match event.kind.as_str() {
        "task_completed" | "task_reopened" | "task_cancelled" => (
            text("fromPath").or_else(|| event.task_id.clone().filter(|id| is_path(id))),
            Some(text("taskPath")?),
        ),
        "task_trashed" => (Some(text("taskPath")?), None),
        _ => return None,
    };
    Some(Move {
        day: event_day(event).to_string(),
        ts: event.ts.clone(),
        completed: event.kind == "task_completed",
        key: event.task_id.clone(),
        from,
        to,
        title: text("displayTitle"),
    })
}

/// Where the logged moves lead.
enum End<'a> {
    At(&'a str),
    Trashed,
    /// Another note came to the place without an event that says that the first
    /// one left.
    Lost,
}

fn follow<'a>(moves: impl Iterator<Item = &'a Move>, path: &'a str, mut moved: bool) -> End<'a> {
    let mut at = path;
    for step in moves {
        if step.from.as_deref() == Some(at) {
            match &step.to {
                Some(to) => at = to,
                None => return End::Trashed,
            }
            moved = true;
        } else if moved && step.to.as_deref() == Some(at) {
            // ponytail: before the first logged move this looks the same as a note
            // that came here before it was planned, so the item takes that note.
            // A plan item that keeps the time it was added would tell them apart.
            return End::Lost;
        }
    }
    End::At(at)
}

/// What one read of the notes and of the event log says about the items of a day.
struct Reading<'a> {
    snapshot: &'a TodaySnapshot,
    notes: Vec<TaskNoteRow>,
    moves: Vec<Move>,
    /// Moves before this one were made before the rollover into the day.
    after_rollover: usize,
    log_error: Option<String>,
}

impl<'a> Reading<'a> {
    fn new(work: &Path, snapshot: &'a TodaySnapshot) -> Result<Self, String> {
        // The log first: a note that moves in between is then missing for one
        // read, and not taken for another note.
        let since = snapshot
            .carryovers
            .iter()
            .filter(|carried| !carried.path_current)
            .map(|carried| carried.carried_from.as_str())
            .chain([snapshot.logical_day.as_str()])
            .min()
            .unwrap_or_default();
        let (events, log_error) = match read_events_since(work, since) {
            Ok(events) => (events, None),
            Err(err) => (
                Vec::new(),
                Some(format!(
                    "{err}. Until the event log can be read, Maru does not know which note a \
                     path in the plan means. Repair the log or its permissions and refresh Today"
                )),
            ),
        };
        let notes = scan_task_notes(work.to_string_lossy().into_owned(), None)?;
        let mut moves = Vec::new();
        let mut after_rollover = 0;
        for event in &events {
            if event.kind == "rollover" && event_day(event) == snapshot.logical_day {
                after_rollover = moves.len();
            }
            moves.extend(move_of(event));
        }
        Ok(Self {
            snapshot,
            notes,
            moves,
            after_rollover,
            log_error,
        })
    }

    fn at(&self, path: &str) -> Option<&TaskNoteRow> {
        self.notes.iter().find(|note| note.rel_path == path)
    }

    fn with_task_id(&self, id: &str) -> Vec<&TaskNoteRow> {
        self.notes
            .iter()
            .filter(|note| string_field(&note.frontmatter, "taskId").as_deref() == Some(id))
            .collect()
    }

    fn note(&self, row: &TaskNoteRow) -> TodayNote {
        let mut earlier: Vec<String> = Vec::new();
        let mut at = row.rel_path.as_str();
        for step in self.moves.iter().rev() {
            if step.to.as_deref() == Some(at) {
                let Some(from) = &step.from else { break };
                at = from;
                if self.at(from).is_none() && !earlier.contains(from) {
                    earlier.push(from.clone());
                }
            } else if step.from.as_deref() == Some(at) {
                break;
            }
        }
        TodayNote {
            row: row.clone(),
            status: status_of(row),
            earlier_paths: earlier,
        }
    }

    /// The moves that count for an item, and the day from which they do.
    fn moves_for(&self, id: &str) -> (&str, impl Iterator<Item = &Move>) {
        let day = self.snapshot.logical_day.as_str();
        let (since, skip) = match carried(self.snapshot, id) {
            Some(carried) if carried.path_current => (day, self.after_rollover),
            Some(carried) => (carried.carried_from.as_str(), 0),
            None => (day, 0),
        };
        let counts = move |step: &&Move| step.day.as_str() >= since;
        (since, self.moves.iter().skip(skip).filter(counts))
    }

    fn resolve(&self, id: &str) -> TodayItemNote {
        let settled = |row: &TaskNoteRow| TodayItemNote {
            state: match status_of(row) {
                TaskStatus::Done | TaskStatus::Cancelled => TodayItemState::Closed,
                _ => TodayItemState::Open,
            },
            reason: None,
            note: Some(self.note(row)),
        };
        let uncertain = |reason| TodayItemNote {
            state: TodayItemState::Uncertain,
            reason: Some(reason),
            note: None,
        };
        let missing = TodayItemNote {
            state: TodayItemState::Missing,
            reason: None,
            note: None,
        };
        match self.with_task_id(id).as_slice() {
            [row] => return settled(row),
            [] => {}
            _ => return uncertain(UncertainReason::DuplicateTaskId),
        }
        if !is_path(id) {
            return missing;
        }
        if self.log_error.is_some() {
            return uncertain(UncertainReason::LogUnreadable);
        }
        let (since, moves) = self.moves_for(id);
        let at = match follow(moves, id, false) {
            End::At(at) => at,
            End::Trashed => return missing,
            End::Lost => return uncertain(UncertainReason::MoveNotLogged),
        };
        let found = self.at(at);
        match found {
            Some(row) if row.bucket == TaskBucket::Archive => settled(row),
            _ if self.may_have_been_archived(at, since) => {
                uncertain(UncertainReason::MoveNotLogged)
            }
            Some(row) => settled(row),
            None => missing,
        }
    }

    /// A note in the archive could be the one that was at `path`: the name fits,
    /// it was closed since that day, and no event says where it came from. This
    /// only takes an answer away; it never leads to a note.
    fn may_have_been_archived(&self, path: &str, since: &str) -> bool {
        self.notes.iter().any(|note| {
            note.bucket == TaskBucket::Archive
                && may_be_same_note(path, &note.rel_path)
                && matches!(status_of(note), TaskStatus::Done | TaskStatus::Cancelled)
                && self.closed_on(note).is_none_or(|day| day.as_str() >= since)
                && !self.came_here_by_event(&note.rel_path)
        })
    }

    fn came_here_by_event(&self, path: &str) -> bool {
        self.moves
            .iter()
            .rev()
            .find(|step| step.to.as_deref() == Some(path) || step.from.as_deref() == Some(path))
            .is_some_and(|step| step.to.as_deref() == Some(path) && step.from.is_some())
    }

    /// A cancelled note has no date of its own, so the file has to tell.
    fn closed_on(&self, note: &TaskNoteRow) -> Option<String> {
        done_day(note).or_else(|| {
            let changed = DateTime::parse_from_rfc3339(note.updated_at.as_deref()?).ok()?;
            let zone = parse_timezone(&self.snapshot.timezone).ok()?;
            Some(changed.with_timezone(&zone).format("%Y-%m-%d").to_string())
        })
    }

    fn completed(&self) -> Vec<CompletedToday> {
        let day = self.snapshot.logical_day.as_str();
        let mut rows: Vec<CompletedToday> = Vec::new();
        let mut listed = BTreeSet::new();
        for (index, event) in self.moves.iter().enumerate() {
            let Some(to) = event.to.as_deref().filter(|_| event.completed) else {
                continue;
            };
            if event.day != day {
                continue;
            }
            let later = &self.moves[index + 1..];
            let at = match follow(later.iter().filter(|step| step.day == day), to, true) {
                // Undone, cancelled or completed again on the same day: the later
                // event speaks for the note.
                End::At(at) if at != to => continue,
                End::Lost => continue,
                End::At(_) => match follow(later.iter(), to, true) {
                    End::At(at) => Some(at),
                    End::Trashed => None,
                    End::Lost => continue,
                },
                End::Trashed => None,
            };
            let by_id = event.key.as_deref().map(|key| self.with_task_id(key));
            let note = match by_id.as_deref() {
                Some([row]) => Some(*row),
                _ => at.and_then(|at| self.at(at)),
            };
            if let Some(row) = note {
                if status_of(row) != TaskStatus::Done || !listed.insert(row.rel_path.as_str()) {
                    continue;
                }
            }
            rows.push(CompletedToday {
                title: note
                    .map(|row| row.display_title.clone())
                    .or_else(|| event.title.clone())
                    .unwrap_or_else(|| file_stem(to)),
                completed_at: Some(event.ts.clone()),
                note: note.map(|row| self.note(row)),
            });
        }
        for row in &self.notes {
            if status_of(row) == TaskStatus::Done
                && string_field(&row.frontmatter, "done").is_some_and(|done| done.starts_with(day))
                && listed.insert(row.rel_path.as_str())
            {
                rows.push(CompletedToday {
                    title: row.display_title.clone(),
                    completed_at: string_field(&row.frontmatter, "completedAt"),
                    note: Some(self.note(row)),
                });
            }
        }
        rows
    }
}

fn status_of(row: &TaskNoteRow) -> TaskStatus {
    task_status(&row.frontmatter, row.bucket)
}

fn done_day(row: &TaskNoteRow) -> Option<String> {
    ["done", "completedAt"]
        .iter()
        .filter_map(|key| string_field(&row.frontmatter, key))
        .find_map(|date| date.get(..10).map(str::to_string))
}

fn file_stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn carried<'a>(snapshot: &'a TodaySnapshot, id: &str) -> Option<&'a CarryoverRef> {
    snapshot
        .carryovers
        .iter()
        .find(|carried| matches!(&carried.item_ref, PlanItemRef::Task { task_id } if task_id == id))
}

/// The ids of the task items in the plan and in the yesterday list.
fn task_ids(snapshot: &TodaySnapshot) -> BTreeSet<String> {
    let planned = snapshot.plan.iter().flat_map(|plan| plan.items());
    planned
        .filter_map(|item| match &item.item_ref {
            PlanItemRef::Task { task_id } => Some(task_id.clone()),
            PlanItemRef::Capture { .. } => None,
        })
        .chain(snapshot.yesterday.iter().map(|item| item.task_id.clone()))
        .collect()
}

/// The notes of a day, from one read. Writes nothing and takes no lock.
pub fn read_today_notes(work_path: String, logical_day: String) -> Result<TodayNotes, String> {
    let work = normalize_existing_dir(&work_path)?;
    let snapshot = load_snapshot(&work, &logical_day)?;
    let reading = Reading::new(&work, &snapshot)?;
    Ok(TodayNotes {
        completed: reading.completed(),
        items: task_ids(&snapshot)
            .into_iter()
            .map(|id| {
                let item = reading.resolve(&id);
                (id, item)
            })
            .collect(),
        logical_day,
        log_error: reading.log_error,
    })
}

/// Rollover: the carryover for each task item of `prior` that names a path. It
/// names the present path, or the same one when the note is not certain.
pub(crate) fn carry_paths(work: &Path, prior: &TodaySnapshot) -> BTreeMap<String, CarryoverRef> {
    let ids = task_ids(prior);
    if !ids.iter().any(|id| is_path(id)) {
        return BTreeMap::new();
    }
    // Without a reading no note is certain. That must not stop the new day.
    let reading = Reading::new(work, prior).ok();
    let mut taken = ids.clone();
    ids.into_iter()
        .filter(|id| is_path(id))
        .map(|id| {
            let now = reading
                .as_ref()
                .and_then(|reading| reading.resolve(&id).note)
                .map(|note| note.row.rel_path);
            // Two items must not get one name; the second keeps its path.
            let now = now.filter(|now| *now == id || taken.insert(now.clone()));
            let first_from = carried(prior, &id)
                .filter(|carried| !carried.path_current)
                .map(|carried| carried.carried_from.clone());
            let carryover = CarryoverRef {
                path_current: now.is_some(),
                carried_from: match &now {
                    None => first_from.unwrap_or_else(|| prior.logical_day.clone()),
                    Some(_) => prior.logical_day.clone(),
                },
                item_ref: PlanItemRef::Task {
                    task_id: now.unwrap_or_else(|| id.clone()),
                },
            };
            (id, carryover)
        })
        .collect()
}

pub mod ipc {
    use super::*;

    #[tauri::command]
    pub async fn read_today_notes(
        work_path: String,
        logical_day: String,
    ) -> Result<TodayNotes, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            crate::atomic_file::PathTransactionLease::test_stage(
                &[std::path::PathBuf::from(&work_path)],
                "worker:read_today_notes",
            );
            super::read_today_notes(work_path, logical_day)
        })
        .await
        .map_err(|err| format!("read_today_notes_task_failed: {err}"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::today::{DailyPlanV1, TaskTransitionKind, TaskTransitionRequest, TodayMutation};
    use crate::today_lifecycle::{task_transition, task_trash};
    use crate::today_store::{today_mutate, today_open};
    use serde_json::json;
    use std::fs;
    use TaskTransitionKind::{Cancel, Complete, Reopen};

    const MON: &str = "2026-07-20";
    const TUE: &str = "2026-07-21";
    const TASK: &str = "tasks/active/task.md";
    const DONE: &str = "tasks/archive/task.md";

    struct Work(tempfile::TempDir);

    impl Work {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            fs::create_dir_all(tmp.path().join(".maru")).unwrap();
            Self(tmp)
        }

        fn path(&self) -> String {
            self.0.path().to_string_lossy().into_owned()
        }

        fn write(&self, rel: &str, frontmatter: &str, title: &str) {
            let path = self.0.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("---\n{frontmatter}\n---\n# {title}\n")).unwrap();
        }

        fn active(&self, title: &str) {
            self.write(TASK, "status: active", title);
        }

        fn log(&self, month: &str) -> std::path::PathBuf {
            self.0
                .path()
                .join(format!(".maru/today/events/{month}.jsonl"))
        }

        fn open(&self, day: &str) -> TodaySnapshot {
            today_open(
                self.path(),
                format!("{day}T09:00:00+09:00"),
                "Asia/Seoul".into(),
                "03:30".into(),
                "21:30".into(),
            )
            .unwrap()
        }

        fn plan(&self, day: &str, ids: &[&str]) {
            let snapshot = self.open(day);
            let items: Vec<_> = ids
                .iter()
                .map(|id| json!({ "itemRef": { "kind": "task", "taskId": id } }))
                .collect();
            let plan: DailyPlanV1 = serde_json::from_value(json!({
                "logicalDay": day, "inputRevision": snapshot.revision, "top": items,
            }))
            .unwrap();
            today_mutate(
                self.path(),
                day.into(),
                snapshot.revision,
                TodayMutation::SetPlan { plan },
            )
            .unwrap();
        }

        fn rows(&self) -> Vec<TaskNoteRow> {
            scan_task_notes(self.path(), None).unwrap()
        }

        /// Runs a transition and gives the path the note has then.
        fn step(&self, day: &str, kind: TaskTransitionKind, key: &str, rel: &str) -> String {
            let rows = self.rows();
            let row = rows.iter().find(|row| row.rel_path == rel).unwrap();
            task_transition(
                self.path(),
                TaskTransitionRequest {
                    task_id: key.into(),
                    task_path: rel.into(),
                    kind,
                    expected_task_hash: row.revision.clone(),
                    bucket_targets: Some(row.bucket_targets.clone()),
                    defer_date: None,
                    date: Some(day.into()),
                    now_iso: Some(format!("{day}T10:00:00+09:00")),
                    web_action_id: None,
                    payload: json!({ "displayTitle": row.display_title }),
                },
            )
            .unwrap();
            let mut now = self.rows().into_iter().map(|row| row.rel_path);
            now.find(|path| rows.iter().all(|row| row.rel_path != *path))
                .unwrap()
        }

        fn read(&self, day: &str) -> TodayNotes {
            read_today_notes(self.path(), day.into()).unwrap()
        }

        /// State, path and title of an item.
        fn item(&self, day: &str, id: &str) -> (TodayItemState, String) {
            let item = self.read(day).items[id].clone();
            let note = item.note.map(|note| {
                assert!(item.reason.is_none());
                format!("{} {}", note.row.rel_path, note.row.display_title)
            });
            (item.state, note.unwrap_or_default())
        }

        /// Title and path of the completed rows.
        fn completed(&self, day: &str) -> Vec<(String, Option<String>)> {
            let rows = self.read(day).completed.into_iter();
            rows.map(|row| (row.title, row.note.map(|note| note.row.rel_path)))
                .collect()
        }
    }

    fn at(state: TodayItemState, note: &str) -> (TodayItemState, String) {
        (state, note.to_string())
    }

    use TodayItemState::{Closed, Missing, Open, Uncertain};

    #[test]
    fn a_path_item_stays_with_its_note_when_another_note_takes_the_path() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        assert_eq!(work.item(TUE, TASK), at(Open, "tasks/active/task.md First"));
        work.step(TUE, Complete, TASK, TASK);
        work.active("Second");
        assert_eq!(
            work.item(TUE, TASK),
            at(Closed, "tasks/archive/task.md First")
        );
        let back = work.step(TUE, Reopen, TASK, DONE);
        assert_eq!(back, "tasks/active/task-2.md");
        assert_eq!(
            work.item(TUE, TASK),
            at(Open, "tasks/active/task-2.md First")
        );
        work.step(TUE, Complete, TASK, &back);
        assert_eq!(
            work.item(TUE, TASK),
            at(Closed, "tasks/archive/task-2.md First")
        );
        assert_eq!(
            work.completed(TUE),
            [("First".into(), Some("tasks/archive/task-2.md".into()))]
        );
        let note = work.read(TUE).items[TASK].note.clone().unwrap();
        // The path of the second note is not an earlier path of the first one.
        assert_eq!(note.earlier_paths, [back, DONE.to_string()]);
    }

    #[test]
    fn an_older_event_names_the_old_path_by_its_key() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        work.step(TUE, Complete, TASK, TASK);
        let log = fs::read_to_string(work.log("2026-07")).unwrap();
        let field = format!("\"fromPath\":\"{TASK}\",");
        assert!(log.contains(&field));
        fs::write(work.log("2026-07"), log.replace(&field, "")).unwrap();
        work.active("Second");
        assert_eq!(
            work.item(TUE, TASK),
            at(Closed, "tasks/archive/task.md First")
        );
    }

    #[test]
    fn a_move_without_an_event_makes_the_item_uncertain() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        for frontmatter in ["status: done\ndone: 2026-07-21", "status: cancelled"] {
            work.write(DONE, frontmatter, "First");
            work.active("Second");
            let item = work.read(TUE).items[TASK].clone();
            assert_eq!(item.state, Uncertain);
            assert_eq!(item.reason, Some(UncertainReason::MoveNotLogged));
            assert!(item.note.is_none());
            fs::remove_file(work.0.path().join(TASK)).unwrap();
            assert_eq!(work.item(TUE, TASK), at(Uncertain, ""));
        }
    }

    #[test]
    fn an_item_is_uncertain_when_another_note_came_to_the_place_of_its_note() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        work.step(TUE, Complete, TASK, TASK);
        // Moved by hand, so no event says that it left the archive path.
        let kept = "tasks/archive/kept.md";
        fs::rename(work.0.path().join(DONE), work.0.path().join(kept)).unwrap();
        work.write("tasks/backlog/task.md", "status: backlog", "Other");
        assert_eq!(
            work.step(TUE, Complete, "other", "tasks/backlog/task.md"),
            DONE
        );
        let item = work.read(TUE).items[TASK].clone();
        assert_eq!(item.reason, Some(UncertainReason::MoveNotLogged));
        assert!(item.note.is_none());
        assert_eq!(
            work.completed(TUE),
            [
                ("Other".into(), Some(DONE.to_string())),
                ("First".into(), Some(kept.to_string())),
            ]
        );
    }

    /// The known limit of `follow`: the log is the same when the second note was
    /// at the path before the item was planned.
    #[test]
    fn a_note_that_came_to_a_path_by_event_is_the_note_of_the_path() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        let backlog = "tasks/backlog/task.md";
        fs::create_dir_all(work.0.path().join("tasks/backlog")).unwrap();
        fs::rename(work.0.path().join(TASK), work.0.path().join(backlog)).unwrap();
        work.write(DONE, "status: done\ndone: 2026-07-01", "Second");
        assert_eq!(work.step(TUE, Reopen, DONE, DONE), TASK);
        assert_eq!(
            work.item(TUE, TASK),
            at(Open, "tasks/active/task.md Second")
        );
    }

    /// The names that `TodayNotes` in `src/lib/today.ts` reads.
    #[test]
    fn the_answer_has_the_names_the_screen_reads() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK, "gone"]);
        work.step(TUE, Complete, TASK, TASK);
        work.write("tasks/backlog/task.md", "status: backlog", "Other");
        let answer = serde_json::to_value(work.read(TUE)).unwrap();
        assert_eq!(answer["logicalDay"], TUE);
        assert!(answer.get("logError").is_none());
        let row = &answer["completed"][0];
        assert_eq!(row["title"], "First");
        assert_eq!(row["completedAt"], format!("{TUE}T10:00:00+09:00"));
        let item = &answer["items"][TASK];
        assert_eq!(item["state"], "closed");
        assert!(item.get("reason").is_none());
        for note in [&row["note"], &item["note"]] {
            assert_eq!(note["relPath"], DONE);
            assert_eq!(note["status"], "done");
            assert_eq!(note["earlierPaths"], json!([TASK]));
            assert!(note["revision"].is_string());
            // Only for a name that is taken in the folder the note would go to.
            assert_eq!(note["bucketTargets"], json!({ "backlog": "task-2.md" }));
        }
        assert_eq!(answer["items"]["gone"], json!({ "state": "missing" }));

        fs::write(work.log("2026-07"), "not json\n").unwrap();
        let answer = serde_json::to_value(work.read(TUE)).unwrap();
        assert!(answer["logError"].is_string());
        assert_eq!(
            answer["items"][TASK],
            json!({ "state": "uncertain", "reason": "logUnreadable" })
        );

        let item_ref = PlanItemRef::Task {
            task_id: TASK.into(),
        };
        let carried = |path_current| {
            let carried_from = MON.to_string();
            serde_json::to_value(CarryoverRef {
                item_ref: item_ref.clone(),
                carried_from,
                path_current,
            })
            .unwrap()
        };
        assert_eq!(carried(true)["pathCurrent"], true);
        assert!(carried(false).get("pathCurrent").is_none());
    }

    #[test]
    fn an_archived_note_of_an_earlier_time_or_another_path_takes_nothing_away() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("Now");
        work.plan(TUE, &[TASK]);
        work.write(DONE, "status: done\ndone: 2026-07-01", "Earlier");
        assert_eq!(work.item(TUE, TASK), at(Open, "tasks/active/task.md Now"));
        // Completed today from another folder, and the event says so.
        work.write("tasks/backlog/task.md", "status: backlog", "Other");
        work.step(TUE, Complete, "other", "tasks/backlog/task.md");
        assert_eq!(work.item(TUE, TASK), at(Open, "tasks/active/task.md Now"));
    }

    #[test]
    fn a_path_item_finds_its_note_when_the_event_has_the_task_id() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.write(TASK, "taskId: 42\nstatus: active", "First");
        work.plan(TUE, &[TASK, "gone"]);
        work.step(TUE, Complete, "42", TASK);
        assert_eq!(
            work.item(TUE, TASK),
            at(Closed, "tasks/archive/task.md First")
        );
        assert_eq!(work.item(TUE, "gone"), at(Missing, ""));
    }

    #[test]
    fn a_task_id_counts_when_one_note_has_it() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.write(TASK, "taskId: 42\nstatus: active", "First");
        work.plan(TUE, &["42"]);
        assert_eq!(work.item(TUE, "42"), at(Open, "tasks/active/task.md First"));
        work.step(TUE, Cancel, "42", TASK);
        assert_eq!(
            work.item(TUE, "42"),
            at(Closed, "tasks/archive/task.md First")
        );
        assert!(work.completed(TUE).is_empty());
        work.write(TASK, "taskId: \"42\"\nstatus: active", "Copy");
        let item = work.read(TUE).items["42"].clone();
        assert_eq!(item.reason, Some(UncertainReason::DuplicateTaskId));
    }

    #[test]
    fn the_status_of_the_note_says_what_was_completed() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        work.step(TUE, Complete, TASK, TASK);
        work.step(TUE, Reopen, TASK, DONE);
        assert!(work.completed(TUE).is_empty());
        // Done on the web, and no event for it.
        work.write(TASK, "status: done\ndone: 2026-07-21", "First");
        assert_eq!(
            work.completed(TUE),
            [("First".into(), Some(TASK.to_string()))]
        );
        work.write(TASK, "status: active\ndone: 2026-07-21", "First");
        assert!(work.completed(TUE).is_empty());
        work.write(TASK, "status: done\ndone: 2026-07-20", "First");
        assert!(work.completed(TUE).is_empty());
    }

    #[test]
    fn a_completed_note_in_the_trash_stays_in_the_list_without_a_note() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        work.step(TUE, Complete, TASK, TASK);
        let hash = work.rows()[0].revision.clone();
        task_trash(work.path(), DONE.into(), hash, None).unwrap();
        // The trash uses the clock, so give the event the day of the test.
        let log = fs::read_dir(work.log("2026-07").parent().unwrap())
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect::<String>();
        let trashed = log.lines().find(|line| line.contains("task_trashed"));
        let mut event: TaskEvent = serde_json::from_str(trashed.unwrap()).unwrap();
        event.day = Some(TUE.into());
        let kept = log.lines().filter(|line| !line.contains("task_trashed"));
        let kept: String = kept.map(|line| format!("{line}\n")).collect();
        let event = serde_json::to_string(&event).unwrap();
        fs::write(work.log("2026-07"), format!("{kept}{event}\n")).unwrap();

        work.write(DONE, "status: done\ndone: 2026-07-01", "Other");
        assert_eq!(work.completed(TUE), [("First".into(), None)]);
        assert_eq!(work.item(TUE, TASK), at(Missing, ""));
    }

    #[test]
    fn an_unreadable_log_keeps_the_completed_notes_and_says_why() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.write("tasks/active/id.md", "taskId: 42\nstatus: active", "Id");
        work.plan(TUE, &[TASK, "42"]);
        work.step(TUE, Complete, TASK, TASK);
        let log = fs::read_to_string(work.log("2026-07")).unwrap();
        fs::write(work.log("2026-07"), format!("{log}not json\n")).unwrap();
        let notes = work.read(TUE);
        assert!(notes.log_error.unwrap().contains("refresh Today"));
        assert_eq!(
            notes.items[TASK].reason,
            Some(UncertainReason::LogUnreadable)
        );
        assert_eq!(notes.items["42"].state, Open);
        assert_eq!(
            work.completed(TUE),
            [("First".into(), Some(DONE.to_string()))]
        );
    }

    #[test]
    fn rollover_writes_the_present_path_across_the_end_of_a_month() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan("2026-07-31", &[TASK]);
        work.step("2026-07-31", Complete, TASK, TASK);
        work.active("Second");
        let next = work.open("2026-08-01");
        assert!(next.carryovers[0].path_current);
        assert_eq!(next.carryovers[0].item_ref.id(), DONE);
        assert_eq!(next.yesterday[0].task_id, DONE);
        assert_eq!(next.plan.unwrap().top[0].item_ref.id(), DONE);
        let first = "tasks/archive/task.md First";
        assert_eq!(work.item("2026-08-01", DONE), at(Closed, first));
        assert!(work.completed("2026-08-01").is_empty());
    }

    #[test]
    fn an_uncertain_item_keeps_its_path_and_its_first_day() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan("2026-07-30", &[TASK]);
        work.step("2026-07-30", Complete, TASK, TASK);
        work.active("Second");
        let log = fs::read_to_string(work.log("2026-07")).unwrap();
        fs::write(work.log("2026-07"), format!("{log}not json\n")).unwrap();
        for day in ["2026-07-31", "2026-08-01"] {
            let next = work.open(day);
            assert_eq!(next.carryovers[0].item_ref.id(), TASK);
            assert_eq!(next.carryovers[0].carried_from, "2026-07-30");
            assert!(!next.carryovers[0].path_current);
            assert_eq!(work.item(day, TASK), at(Uncertain, ""));
        }
        let log = fs::read_to_string(work.log("2026-07")).unwrap();
        fs::write(work.log("2026-07"), log.replace("not json\n", "")).unwrap();
        assert_eq!(
            work.item("2026-08-01", TASK),
            at(Closed, "tasks/archive/task.md First")
        );
    }

    #[test]
    fn a_move_before_the_rollover_does_not_count_for_a_present_path() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.write(DONE, "status: done\ndone: 2026-07-01", "Earlier");
        work.plan(MON, &[TASK]);
        // On Tuesday, before Today is opened: the earlier note leaves the
        // archive, and the first one takes its path there.
        let earlier = work.step(TUE, Reopen, "earlier", DONE);
        assert_eq!(earlier, "tasks/active/task-2.md");
        work.step(TUE, Complete, TASK, TASK);
        work.open(TUE);
        assert_eq!(
            work.item(TUE, DONE),
            at(Closed, "tasks/archive/task.md First")
        );
        // A move after it does.
        work.step(TUE, Reopen, DONE, DONE);
        assert_eq!(work.item(TUE, DONE), at(Open, "tasks/active/task.md First"));
    }

    #[test]
    fn two_items_never_get_one_path_at_rollover() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(MON, &[TASK, DONE]);
        work.step(MON, Complete, TASK, TASK);
        let next = work.open(TUE);
        let ids: Vec<_> = next.plan.as_ref().unwrap().items().collect();
        assert_eq!(ids[0].item_ref.id(), TASK);
        assert_eq!(ids[1].item_ref.id(), DONE);
        let first = at(Closed, "tasks/archive/task.md First");
        assert_eq!(work.item(TUE, TASK), first);
    }
}
