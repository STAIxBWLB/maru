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
use crate::today_store::{event_day, load_snapshot, read_events_from_month};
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
    /// By the id in the item: a `taskId` or a path. Also the path of a note that
    /// no item names yet, when another note was there before.
    pub items: BTreeMap<String, TodayItemNote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_error: Option<String>,
}

/// One event that says where a note went.
struct Move {
    day: String,
    kind: String,
    ts: String,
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

fn move_of(event: &TaskEvent, before: &[Move]) -> Option<Move> {
    let text = |key: &str| string_field(&event.payload, key);
    // An older event has only its key. An undo in "Done today" has the key of
    // the plan, and then it starts where the closing with that key led. After
    // such an undo to another path, a closing can mean the note there or one
    // that has the path of the key now.
    let by_key = || {
        let key = event.task_id.as_ref().filter(|id| is_path(id))?;
        let last = before.iter().rfind(|step| step.key.as_ref() == Some(key));
        let undo = event.kind == "task_reopened";
        match last {
            Some(step) if undo && step.kind != "task_reopened" => step.to.clone(),
            Some(step) if !undo && step.kind == "task_reopened" => {
                step.to.clone().filter(|to| to == key)
            }
            _ => Some(key.clone()),
        }
    };
    let (from, to) = match event.kind.as_str() {
        "task_completed" | "task_reopened" | "task_cancelled" => {
            (text("fromPath").or_else(by_key), Some(text("taskPath")?))
        }
        "task_trashed" => (Some(text("taskPath")?), None),
        _ => return None,
    };
    Some(Move {
        day: event_day(event).to_string(),
        kind: event.kind.clone(),
        ts: event.ts.clone(),
        key: event.task_id.clone(),
        from,
        to,
        title: text("displayTitle"),
    })
}

/// Where the logged moves lead.
enum End<'a> {
    At(&'a str),
    /// The place from which it went to the trash.
    Trashed(&'a str),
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
                None => return End::Trashed(at),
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
    /// In the order in which they were written.
    moves: Vec<Move>,
    /// Per day that a rollover opened: the number of moves before the rollover.
    rollovers: BTreeMap<String, usize>,
    /// Per day: the number of moves before its first event.
    first_events: BTreeMap<String, usize>,
    log_error: Option<String>,
}

impl<'a> Reading<'a> {
    fn new(work: &Path, snapshot: &'a TodaySnapshot) -> Result<Self, String> {
        // The log first: a note that moves in between is then missing for one
        // read, and not taken for another note.
        let day = snapshot.logical_day.as_str();
        let since = snapshot
            .carryovers
            .iter()
            .map(|carried| carried.carried_from.as_str())
            .chain([day])
            .min()
            .unwrap_or(day);
        let (events, log_error) = match read_events_from_month(work, since) {
            Ok(events) => (events, None),
            Err(err) => (
                Vec::new(),
                Some(format!(
                    "{err}. Until the event log can be read, Maru does not know which note a \
                     path in the plan means. Repair the log or its permissions and refresh Today"
                )),
            ),
        };
        let notes = scan_task_notes(work.to_string_lossy().into_owned(), None).map_err(|err| {
            format!(
                "Cannot read the task notes ({err}). Check that the folders for tasks can be read \
                 and that none of them is a file, then refresh Today"
            )
        })?;
        let mut moves = Vec::new();
        let mut rollovers = BTreeMap::new();
        let mut first_events = BTreeMap::new();
        for event in &events {
            let day = event_day(event).to_string();
            first_events.entry(day.clone()).or_insert(moves.len());
            if event.kind == "rollover" {
                rollovers.insert(day, moves.len());
            }
            let step = move_of(event, &moves);
            moves.extend(step);
        }
        Ok(Self {
            snapshot,
            notes,
            moves,
            rollovers,
            first_events,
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

    /// Paths that name a note without a `taskId` and that another note had
    /// before. An item for the present note could mean the other one.
    fn reused_paths(&self) -> impl Iterator<Item = String> + '_ {
        let left = self.moves.iter().filter_map(|step| step.from.as_deref());
        left.filter_map(|path| self.at(path))
            .filter(|note| string_field(&note.frontmatter, "taskId").is_none())
            .map(|note| note.rel_path.clone())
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

    /// The moves that count for an item, and the day from which they do. The
    /// place in the log decides: "Apply web changes" writes a completion with
    /// the day on which it was made, also when that day is over.
    fn moves_for(&self, id: &str) -> (&str, impl Iterator<Item = &Move>) {
        let since = match carried(self.snapshot, id) {
            Some(carried) if !carried.path_current => carried.carried_from.as_str(),
            _ => self.snapshot.logical_day.as_str(),
        };
        let opened = self.rollovers.get(since).copied().unwrap_or_else(|| {
            let later = self.first_events.range(since.to_string()..);
            later.map(|(_, at)| *at).min().unwrap_or(self.moves.len())
        });
        (since, self.moves[opened..].iter())
    }

    fn resolve(&self, id: &str) -> TodayItemNote {
        let settled = |row: &TaskNoteRow| TodayItemNote {
            state: if is_closed(row) {
                TodayItemState::Closed
            } else {
                TodayItemState::Open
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
        let (at, trashed) = match follow(moves, id, false) {
            End::At(at) => (at, false),
            End::Trashed(at) => (at, true),
            End::Lost => return uncertain(UncertainReason::MoveNotLogged),
        };
        // A later note at the path may have made the logged move.
        if at != id && self.may_have_been_archived(id, since) {
            return uncertain(UncertainReason::MoveNotLogged);
        }
        // What is at the place after the trash is another note.
        match self.at(at).filter(|_| !trashed) {
            Some(row)
                if row.bucket == TaskBucket::Archive
                    && (!is_closed(row) || self.came_here_by_event(row)) =>
            {
                settled(row)
            }
            _ if self.may_have_been_archived(at, since) => {
                uncertain(UncertainReason::MoveNotLogged)
            }
            Some(row) => settled(row),
            None => missing,
        }
    }

    /// A note in the archive could be the one that was at `path`: the name fits,
    /// it was closed since that day, and no event of it says from where. This
    /// only takes an answer away; it never leads to a note.
    fn may_have_been_archived(&self, path: &str, since: &str) -> bool {
        self.notes.iter().any(|note| {
            note.bucket == TaskBucket::Archive
                && may_be_same_note(path, &note.rel_path)
                && is_closed(note)
                && self.closed_on(note).is_none_or(|day| day.as_str() >= since)
                && !self.came_here_by_event(note)
        })
    }

    /// The event must fit the note: the one that it is about can be gone, and
    /// another one in its place, without an event.
    fn came_here_by_event(&self, note: &TaskNoteRow) -> bool {
        let path = Some(note.rel_path.as_str());
        self.moves
            .iter()
            .rfind(|step| step.to.as_deref() == path || step.from.as_deref() == path)
            .filter(|step| step.to.as_deref() == path && step.from.is_some())
            .is_some_and(|step| match status_of(note) {
                TaskStatus::Done => {
                    step.kind == "task_completed"
                        && done_day(note).as_deref() == Some(step.day.as_str())
                }
                _ => step.kind == "task_cancelled",
            })
    }

    /// A cancelled note has no date of its own, so the file has to tell.
    fn closed_on(&self, note: &TaskNoteRow) -> Option<String> {
        done_day(note).or_else(|| {
            let changed = DateTime::parse_from_rfc3339(note.updated_at.as_deref()?).ok()?;
            let zone = parse_timezone(&self.snapshot.timezone).ok()?;
            Some(changed.with_timezone(&zone).format("%Y-%m-%d").to_string())
        })
    }

    /// The notes that say that they were completed on the day. The log adds
    /// those that are in the trash now.
    fn completed(&self) -> Vec<CompletedToday> {
        let day = self.snapshot.logical_day.as_str();
        let of_day = |row: &&TaskNoteRow| {
            status_of(row) == TaskStatus::Done && done_day(row).as_deref() == Some(day)
        };
        // The place of a row in the log, which gives the order: its last event, when
        // that is a completion of this day. An event with a `taskId` is about the
        // note with that ID, also after a move that is not logged; one with a path
        // is about the note there. A note without such a completion comes last.
        let logged = |row: &TaskNoteRow| {
            let path = Some(row.rel_path.as_str());
            let id = string_field(&row.frontmatter, "taskId");
            let unique = id
                .as_deref()
                .is_some_and(|id| self.with_task_id(id).len() == 1);
            let last = self.moves.iter().rposition(|event| {
                let here = event.to.as_deref() == path || event.from.as_deref() == path;
                match event.key.as_deref().filter(|key| !is_path(key)) {
                    // A note with this ID is back from the trash.
                    Some(_) if unique && event.kind == "task_trashed" => false,
                    Some(key) => id.as_deref() == Some(key) && (unique || here),
                    None => here,
                }
            })?;
            let event = &self.moves[last];
            (event.kind == "task_completed" && event.day == day).then_some(last)
        };
        let mut rows: Vec<(usize, CompletedToday)> = self
            .notes
            .iter()
            .filter(of_day)
            .map(|row| {
                let listed = CompletedToday {
                    title: row.display_title.clone(),
                    completed_at: string_field(&row.frontmatter, "completedAt"),
                    note: Some(self.note(row)),
                };
                (logged(row).unwrap_or(usize::MAX), listed)
            })
            .collect();
        for (index, event) in self.moves.iter().enumerate() {
            let Some(to) = event.to.as_deref() else {
                continue;
            };
            if event.kind != "task_completed" || event.day != day {
                continue;
            }
            let later = &self.moves[index + 1..];
            let next = later
                .iter()
                .find(|step| step.from.as_deref() == Some(to) || step.to.as_deref() == Some(to));
            // Undone, cancelled or completed again, on this or a later day: the
            // later event speaks for the note.
            if next.is_some_and(|step| step.to.is_some()) {
                continue;
            }
            let trashed = matches!(follow(later.iter(), to, true), End::Trashed(_));
            let key = event.key.as_deref();
            if trashed && key.is_none_or(|key| self.with_task_id(key).len() != 1) {
                let listed = CompletedToday {
                    title: event.title.clone().unwrap_or_else(|| file_stem(to)),
                    completed_at: Some(event.ts.clone()),
                    note: None,
                };
                rows.push((index, listed));
            }
        }
        rows.sort_by_key(|(place, _)| *place);
        rows.into_iter().map(|(_, row)| row).collect()
    }
}

fn status_of(row: &TaskNoteRow) -> TaskStatus {
    task_status(&row.frontmatter, row.bucket)
}

fn is_closed(row: &TaskNoteRow) -> bool {
    matches!(status_of(row), TaskStatus::Done | TaskStatus::Cancelled)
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
    let snapshot = load_snapshot(&work, &logical_day).map_err(|err| {
        format!(
            "Cannot read the state of Today for {logical_day} ({err}). Check that the files in \
             .maru/today can be read, then open Today again"
        )
    })?;
    let reading = Reading::new(&work, &snapshot)?;
    Ok(TodayNotes {
        completed: reading.completed(),
        items: task_ids(&snapshot)
            .into_iter()
            .chain(reading.reused_paths())
            .map(|id| {
                let item = reading.resolve(&id);
                (id, item)
            })
            .collect(),
        logical_day,
        log_error: reading.log_error,
    })
}

/// What a rollover writes for the task items that name a path: the present
/// path, or the same one when the note is not certain.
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
            let note = reading.as_ref().and_then(|read| read.resolve(&id).note);
            // Two items must not get one name; the second keeps its path.
            let now = note
                .map(|note| note.row.rel_path)
                .filter(|now| *now == id || taken.insert(now.clone()));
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
        .map_err(|err| {
            format!(
                "read_today_notes_task_failed: {err}. The read of the notes stopped before it \
                 ended. Refresh Today; if this stays, restart Maru"
            )
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::update_task_status;
    use crate::today::{
        DailyPlanV1, TaskTransitionKind, TaskTransitionRequest, TodayFinalizeAction,
        TodayFinalizeSetupRequest, TodayMutation, UnresolvedPolicy,
    };
    use crate::today_lifecycle::{task_transition, task_trash};
    use crate::today_store::{today_finalize_setup, today_mutate, today_open};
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
            self.step_at(day, &format!("{day}T10:00:00+09:00"), kind, key, rel)
        }

        fn step_at(
            &self,
            day: &str,
            now: &str,
            kind: TaskTransitionKind,
            key: &str,
            rel: &str,
        ) -> String {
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
                    now_iso: Some(now.into()),
                    web_action_id: None,
                    payload: json!({ "displayTitle": row.display_title }),
                },
            )
            .unwrap();
            let mut now = self.rows().into_iter().map(|row| row.rel_path);
            now.find(|path| rows.iter().all(|row| row.rel_path != *path))
                .unwrap()
        }

        /// "Keep for later" in the setup of a day.
        fn skip(&self, day: &str) -> TodaySnapshot {
            let snapshot = self.open(day);
            let request = TodayFinalizeSetupRequest {
                logical_day: day.into(),
                expected_revision: snapshot.revision,
                idempotency_key: format!("skip-{day}"),
                action: TodayFinalizeAction::Skip,
                plan: None,
                captures: Vec::new(),
                unresolved_policy: UnresolvedPolicy::KeepLater,
            };
            today_finalize_setup(self.path(), request).unwrap().snapshot
        }

        /// The checkbox and the details in Tasks, which write no event.
        fn set_status(&self, rel: &str, status: TaskStatus) {
            let rows = self.rows();
            let row = rows.iter().find(|row| row.rel_path == rel).unwrap();
            update_task_status(
                row.revision.clone(),
                self.path(),
                rel.into(),
                status,
                None,
                Some(row.bucket_targets.clone()),
            )
            .unwrap();
        }

        fn trash(&self, day: &str, rel: &str) {
            let rows = self.rows();
            let row = rows.iter().find(|row| row.rel_path == rel).unwrap();
            task_trash(self.path(), rel.into(), row.revision.clone(), None).unwrap();
            // The trash uses the clock, so give the event the day of the test.
            let log = fs::read_dir(self.log("2026-07").parent().unwrap())
                .unwrap()
                .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
                .collect::<String>();
            let trashed = log.lines().find(|line| line.contains("task_trashed"));
            let mut event: TaskEvent = serde_json::from_str(trashed.unwrap()).unwrap();
            event.day = Some(day.into());
            let kept = log.lines().filter(|line| !line.contains("task_trashed"));
            let kept: String = kept.map(|line| format!("{line}\n")).collect();
            let event = serde_json::to_string(&event).unwrap();
            fs::write(self.log("2026-07"), format!("{kept}{event}\n")).unwrap();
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
    fn a_new_note_at_the_old_path_of_an_archived_one_is_known_before_it_is_planned() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[]);
        work.step(TUE, Complete, TASK, TASK);
        assert!(!work.read(TUE).items.contains_key(TASK));
        // A note with a taskId is not named by its path.
        work.write(TASK, "taskId: second\nstatus: active", "Second");
        assert!(!work.read(TUE).items.contains_key(TASK));
        work.active("Second");
        // What an item with this path would mean, as Execute shows it.
        let first = at(Closed, "tasks/archive/task.md First");
        assert_eq!(work.item(TUE, TASK), first);
        work.plan(TUE, &[TASK]);
        assert_eq!(work.item(TUE, TASK), first);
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
        work.trash(TUE, DONE);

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

    #[test]
    fn an_older_undo_starts_where_the_completion_led() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        let strip = || {
            let log = fs::read_to_string(work.log("2026-07")).unwrap();
            let log = log
                .replace(&format!("\"fromPath\":\"{TASK}\","), "")
                .replace(&format!("\"fromPath\":\"{DONE}\","), "");
            assert!(!log.contains("fromPath"));
            fs::write(work.log("2026-07"), log).unwrap();
        };
        // The screen named the note by the path of the plan each time.
        work.step(TUE, Complete, TASK, TASK);
        work.step(TUE, Reopen, TASK, DONE);
        strip();
        assert_eq!(work.item(TUE, TASK), at(Open, "tasks/active/task.md First"));
        assert!(work.completed(TUE).is_empty());
        work.step(TUE, Complete, TASK, TASK);
        strip();
        let first = at(Closed, "tasks/archive/task.md First");
        assert_eq!(work.item(TUE, TASK), first);
        assert_eq!(
            work.completed(TUE),
            [("First".into(), Some(DONE.to_string()))]
        );
    }

    #[test]
    fn a_logged_move_of_a_later_note_does_not_hide_the_missing_event() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        work.write(DONE, "status: done\ndone: 2026-07-21", "First");
        work.active("Second");
        let second = work.step(TUE, Complete, TASK, TASK);
        assert_eq!(second, "tasks/archive/task-2.md");
        let item = work.read(TUE).items[TASK].clone();
        assert_eq!(item.reason, Some(UncertainReason::MoveNotLogged));
        assert!(item.note.is_none());
    }

    #[test]
    fn a_move_before_an_earlier_rollover_does_not_count_after_an_unreadable_log() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.write(DONE, "status: done\ndone: 2026-07-01", "Earlier");
        work.plan(MON, &[TASK]);
        work.step(TUE, Reopen, "earlier", DONE);
        work.step(TUE, Complete, TASK, TASK);
        work.open(TUE);
        let log = fs::read_to_string(work.log("2026-07")).unwrap();
        fs::write(work.log("2026-07"), format!("{log}not json\n")).unwrap();
        let next = work.open("2026-07-22");
        assert!(!next.carryovers[0].path_current);
        assert_eq!(next.carryovers[0].carried_from, TUE);
        let log = fs::read_to_string(work.log("2026-07")).unwrap();
        fs::write(work.log("2026-07"), log.replace("not json\n", "")).unwrap();
        let first = at(Closed, "tasks/archive/task.md First");
        assert_eq!(work.item("2026-07-22", DONE), first);
    }

    /// "Apply web changes" writes the day on which the person tapped.
    #[test]
    fn a_completion_of_the_day_before_counts_after_the_rollover() {
        for (day, next) in [(MON, TUE), ("2026-07-31", "2026-08-01")] {
            for carried in [true, false] {
                let _home = crate::atomic_file::phase08_06::Home::new();
                let work = Work::new();
                work.active("First");
                work.plan(day, &[if carried { TASK } else { "other" }]);
                work.plan(next, &[TASK]);
                work.step(day, Complete, TASK, TASK);
                work.active("Second");
                let first = at(Closed, "tasks/archive/task.md First");
                assert_eq!(work.item(next, TASK), first, "{next} {carried}");
                assert!(work.completed(next).is_empty());
            }
        }
    }

    #[test]
    fn a_completed_row_says_what_the_note_says() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        work.step(TUE, Complete, TASK, TASK);
        work.step(TUE, Reopen, TASK, DONE);
        work.step(TUE, Complete, TASK, TASK);
        let time = "2026-07-21T17:00:00+09:00";
        work.write(DONE, &format!("status: done\ncompletedAt: {time}"), "First");
        let rows = work.read(TUE).completed;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].completed_at.as_deref(), Some(time));
        // Set back to active in the details, which writes no event.
        fs::remove_file(work.0.path().join(DONE)).unwrap();
        work.active("First");
        assert!(work.completed(TUE).is_empty());
        // Only the time is in the note, and the log does not know it.
        work.write(
            "tasks/archive/old.md",
            &format!("status: done\ncompletedAt: {time}"),
            "Old",
        );
        let old = ("Old".to_string(), Some("tasks/archive/old.md".to_string()));
        assert_eq!(work.completed(TUE), [old]);
    }

    #[test]
    fn a_rollover_does_not_store_that_a_note_is_done() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(MON, &[TASK]);
        // Completed on Tuesday before Today is opened, then undone from the row
        // of "Done today", which has the key of Monday's plan.
        work.step(TUE, Complete, TASK, TASK);
        let next = work.skip(TUE);
        assert_eq!(next.yesterday[0].task_id, DONE);
        assert_eq!(next.yesterday[0].status, "planned");
        assert_eq!(work.item(TUE, DONE).0, Closed);
        work.step(TUE, Reopen, TASK, DONE);
        let next = work.open("2026-07-22");
        assert_eq!(next.yesterday[0].task_id, TASK);
        assert_eq!(next.yesterday[0].status, "planned");
        assert_eq!(work.item("2026-07-22", TASK).0, Open);
    }

    #[test]
    fn an_event_about_an_earlier_note_does_not_speak_for_the_one_in_its_place() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        let calendar = "tasks/calendar/task.md";
        work.write(calendar, "status: active", "Meeting");
        work.active("First");
        work.plan(TUE, &[TASK]);
        assert_eq!(work.step(TUE, Complete, calendar, calendar), DONE);
        // To the backlog in the details, then the checkbox for the planned note.
        // Neither writes an event.
        work.set_status(DONE, TaskStatus::Backlog);
        work.set_status(TASK, TaskStatus::Done);
        assert!(work.0.path().join(DONE).exists());
        work.active("Second");
        let second = work.step(TUE, Complete, TASK, TASK);
        assert_eq!(second, "tasks/archive/task-2.md");
        let item = work.read(TUE).items[TASK].clone();
        assert_eq!(item.reason, Some(UncertainReason::MoveNotLogged));
        assert!(item.note.is_none());
    }

    #[test]
    fn a_web_completion_of_last_month_counts_when_it_is_applied_late() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan("2026-07-31", &[TASK]);
        work.skip("2026-08-01");
        let next = work.open("2026-08-02");
        assert_eq!(next.yesterday[0].task_id, TASK);
        work.step("2026-07-31", Complete, TASK, TASK);
        work.active("Second");
        let first = at(Closed, "tasks/archive/task.md First");
        assert_eq!(work.item("2026-08-02", TASK), first);
        // The day on which it was made has it too.
        let done = [("First".to_string(), Some(DONE.to_string()))];
        assert_eq!(work.completed("2026-07-31"), done);
        assert!(work.completed("2026-08-02").is_empty());
    }

    #[test]
    fn an_older_completion_of_a_second_note_does_not_close_the_first_one() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        work.step(TUE, Complete, TASK, TASK);
        work.active("Second");
        let first = work.step(TUE, Reopen, TASK, DONE);
        assert_eq!(first, "tasks/active/task-2.md");
        // The way atask 0.3.0 writes it: the path as the key and no `fromPath`.
        work.step(TUE, Complete, TASK, TASK);
        let log = fs::read_to_string(work.log("2026-07")).unwrap();
        let (before, last) = log.trim_end().rsplit_once('\n').unwrap();
        let field = format!("\"fromPath\":\"{TASK}\",");
        assert!(last.contains(&field));
        let last = last.replace(&field, "");
        fs::write(work.log("2026-07"), format!("{before}\n{last}\n")).unwrap();
        // The screen of that time could mean the first note with this key too.
        let item = work.read(TUE).items[TASK].clone();
        assert_eq!(item.reason, Some(UncertainReason::MoveNotLogged));
        assert!(item.note.is_none());
    }

    #[test]
    fn a_completion_after_midnight_counts_for_the_day_that_is_not_over() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(MON, &[TASK]);
        work.step_at(MON, "2026-07-21T01:00:00+09:00", Complete, TASK, TASK);
        let done = [("First".to_string(), Some(DONE.to_string()))];
        assert_eq!(work.completed(MON), done);
        work.open(TUE);
        assert!(work.completed(TUE).is_empty());
        let first = at(Closed, "tasks/archive/task.md First");
        assert_eq!(work.item(TUE, DONE), first);
    }

    #[test]
    fn a_second_note_in_the_archive_is_not_the_one_completed_there() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(MON, &[TASK]);
        work.step(MON, Complete, TASK, TASK);
        work.open(TUE);
        let first = at(Closed, "tasks/archive/task.md First");
        assert_eq!(work.item(TUE, DONE), first);
        // The first one is open again, and the second one took its free place.
        // No event says so.
        work.set_status(DONE, TaskStatus::Active);
        assert_eq!(work.rows()[0].rel_path, TASK);
        assert_eq!(work.item(TUE, DONE), at(Missing, ""));
        work.write("tasks/backlog/task.md", "status: backlog", "Second");
        work.set_status("tasks/backlog/task.md", TaskStatus::Done);
        assert!(work.rows().iter().any(|row| row.rel_path == DONE));
        assert_eq!(work.item(TUE, DONE), at(Uncertain, ""));
        assert!(work.completed(MON).is_empty());
        work.write(DONE, "status: done", "Second");
        assert!(work.completed(MON).is_empty());
    }

    #[test]
    fn a_later_note_in_the_trash_does_not_hide_a_missing_event() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(TUE, &[TASK]);
        work.set_status(TASK, TaskStatus::Done);
        assert_eq!(work.item(TUE, TASK), at(Uncertain, ""));
        work.active("Second");
        work.trash(TUE, TASK);
        assert_eq!(work.item(TUE, TASK), at(Uncertain, ""));
    }

    #[test]
    fn a_note_completed_again_under_another_name_leaves_the_list_of_the_first_day() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.write(TASK, "taskId: first\nstatus: active", "First");
        work.plan(MON, &["first"]);
        work.step(MON, Complete, "first", TASK);
        work.open(TUE);
        work.active("Second");
        let back = work.step(TUE, Reopen, "first", DONE);
        assert_eq!(back, "tasks/active/task-2.md");
        let done = work.step(TUE, Complete, "first", &back);
        // `atask` writes no old path.
        let log = fs::read_to_string(work.log("2026-07")).unwrap();
        let log: String = [TASK, DONE, &back].iter().fold(log, |log, from| {
            log.replace(&format!("\"fromPath\":\"{from}\","), "")
        });
        assert!(!log.contains("fromPath"));
        fs::write(work.log("2026-07"), log).unwrap();
        assert!(work.completed(MON).is_empty());
        assert_eq!(work.completed(TUE), [("First".into(), Some(done))]);
    }

    #[test]
    fn a_completed_note_keeps_its_place_in_the_list_after_a_move_without_an_event() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        let other = "tasks/active/other.md";
        work.write(TASK, "taskId: first\nstatus: active", "First");
        work.write(other, "taskId: second\nstatus: active", "Second");
        work.plan(TUE, &["first", "second"]);
        let first = work.step(TUE, Complete, "first", TASK);
        let second = work.step(TUE, Complete, "second", other);
        let moved = "tasks/backlog/task.md";
        fs::create_dir_all(work.0.path().join("tasks/backlog")).unwrap();
        fs::rename(work.0.path().join(first), work.0.path().join(moved)).unwrap();
        assert_eq!(
            work.completed(TUE),
            [
                ("First".into(), Some(moved.to_string())),
                ("Second".into(), Some(second))
            ]
        );
    }

    #[test]
    fn a_completion_that_was_undone_gives_no_place_in_the_list() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        let other = "tasks/active/other.md";
        work.write(TASK, "taskId: first\nstatus: active", "First");
        work.write(other, "taskId: second\nstatus: active", "Second");
        work.plan(TUE, &["first", "second"]);
        let first = work.step(TUE, Complete, "first", TASK);
        work.step(TUE, Reopen, "first", &first);
        let second = work.step(TUE, Complete, "second", other);
        let order = [
            ("Second".to_string(), Some(second)),
            ("First".to_string(), Some(first)),
        ];
        // Marked done again without an event, in the details of the task.
        let done = format!("taskId: first\nstatus: done\ndone: {TUE}");
        work.write(TASK, &done, "First");
        let titles = work.completed(TUE).into_iter().map(|(title, _)| title);
        assert_eq!(titles.collect::<Vec<_>>(), ["Second", "First"]);
        // Completed again by a web action, which names the note by its path.
        work.write(TASK, "taskId: first\nstatus: active", "First");
        work.step(TUE, Complete, TASK, TASK);
        assert_eq!(work.completed(TUE), order);
    }

    #[test]
    fn a_completion_of_another_note_gives_no_place_in_the_list() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        let old = "tasks/active/old.md";
        work.write(old, "status: active", "Old");
        work.plan(MON, &[old]);
        let reused = work.step(MON, Complete, old, old);
        work.step(MON, Reopen, old, &reused);
        work.open(TUE);
        let other = "tasks/active/other.md";
        work.active("First");
        work.write(other, "status: active", "Second");
        let first = work.step(TUE, Complete, TASK, TASK);
        let second = work.step(TUE, Complete, other, other);
        // Renamed in Files, without an event.
        let root = work.0.path();
        fs::rename(root.join(second), root.join(&reused)).unwrap();
        assert_eq!(
            work.completed(TUE),
            [
                ("First".into(), Some(first)),
                ("Second".into(), Some(reused))
            ]
        );
    }

    #[test]
    fn a_completion_on_a_later_day_is_not_listed_on_the_day_before() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(MON, &[TASK]);
        work.step(MON, Complete, TASK, TASK);
        work.open(TUE);
        work.step(TUE, Reopen, TASK, DONE);
        work.step(TUE, Complete, TASK, TASK);
        assert!(work.completed(MON).is_empty());
        let done = [("First".to_string(), Some(DONE.to_string()))];
        assert_eq!(work.completed(TUE), done);
    }

    #[test]
    fn a_damaged_day_in_a_carryover_is_an_error_of_the_log() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = Work::new();
        work.active("First");
        work.plan(MON, &[TASK]);
        work.open(TUE);
        let state = work.0.path().join(format!(".maru/today/{TUE}.json"));
        let raw = fs::read_to_string(&state).unwrap();
        let day = format!("\"carriedFrom\": \"{MON}\"");
        assert!(raw.contains(&day), "{raw}");
        fs::write(&state, raw.replace(&day, "\"carriedFrom\": \"1\"")).unwrap();
        assert!(work.read(TUE).log_error.is_some());
    }
}
