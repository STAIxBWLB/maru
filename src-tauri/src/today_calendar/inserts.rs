//! The events a day plan sent to Google Calendar, `.maru/today/<day>.inserts.json` (#788).
//!
//! An entry is written before the call and settled right after it, so it knows
//! about an event the plan has lost: a changed plan, an undo, a removed item or
//! a crash. Every read of a day applies the entries with `overlay`; only the
//! person clearing the item removes one that may stand for a real event.
//!
//! The file is not part of the snapshot, whose revision and undo history must
//! not change when an insert is settled.

use super::*;
use crate::atomic_file::write_atomic;
use crate::today::UnconfirmedEvent;
use crate::today_outbox::PROVIDER_OUTCOME_UNKNOWN;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "result",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum InsertResult {
    /// No reply was stored. Unknown, unless the call is running right now.
    Pending,
    Unknown {
        detail: String,
    },
    Created {
        event_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InsertEntry {
    #[serde(flatten)]
    pub event: UnconfirmedEvent,
    #[serde(flatten)]
    pub result: InsertResult,
}

fn path(work: &Path, logical_day: &str) -> PathBuf {
    work.join(".maru/today")
        .join(format!("{logical_day}.inserts.json"))
}

pub(crate) fn load(work: &Path, logical_day: &str) -> Result<Vec<InsertEntry>, String> {
    let unreadable = |err: String| {
        format!(
            "today_inserts_unreadable: Maru cannot read .maru/today/{logical_day}.inserts.json, the list of events it sent to Google Calendar for this day ({err}). Check Google Calendar for them, then repair or remove that file and try again"
        )
    };
    match fs::read_to_string(path(work, logical_day)) {
        Ok(raw) => serde_json::from_str(&raw).map_err(|err| unreadable(err.to_string())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(unreadable(err.to_string())),
    }
}

pub(crate) fn save(work: &Path, logical_day: &str, entries: &[InsertEntry]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(entries)
        .map_err(|err| format!("Cannot serialize the sent calendar events: {err}"))?;
    write_atomic(&path(work, logical_day), json.as_bytes())
}

// --- The insert that is running ----------------------------------------------

type InsertKey = (PathBuf, String, PlanItemRef);
static RUNNING: Mutex<Vec<InsertKey>> = Mutex::new(Vec::new());

/// Held from before the entry is written until it is settled, so that a plan
/// change meanwhile does not take the pending entry for a crashed one.
pub(super) struct RunningInsert(InsertKey);

impl RunningInsert {
    pub(super) fn start(work: &Path, logical_day: &str, item_ref: &PlanItemRef) -> Self {
        let key = (
            work.to_path_buf(),
            logical_day.to_string(),
            item_ref.clone(),
        );
        RUNNING
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .push(key.clone());
        Self(key)
    }
}

impl Drop for RunningInsert {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .retain(|key| *key != self.0);
    }
}

fn is_running(work: &Path, logical_day: &str, entry: &InsertEntry) -> bool {
    entry.result == InsertResult::Pending
        && RUNNING
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .iter()
            .any(|(root, day, item_ref)| {
                root == work && day == logical_day && *item_ref == entry.event.item_ref
            })
}

// --- What a day shows --------------------------------------------------------

/// The item an entry belongs to now: a capture may have become a task since.
fn current_ref(snapshot: &TodaySnapshot, item_ref: &PlanItemRef) -> PlanItemRef {
    if let PlanItemRef::Capture { capture_id } = item_ref {
        if let Some(task_id) = snapshot
            .capture_decisions
            .get(capture_id)
            .and_then(|decision| decision.task_id.clone())
        {
            return PlanItemRef::Task { task_id };
        }
    }
    item_ref.clone()
}

fn belongs_to(snapshot: &TodaySnapshot, entry: &InsertEntry, item_ref: &PlanItemRef) -> bool {
    entry.event.item_ref == *item_ref || current_ref(snapshot, &entry.event.item_ref) == *item_ref
}

pub(super) fn unconfirmed_state(destination: &str, detail: &str) -> CalendarSyncState {
    let mut message = format!(
        "{PROVIDER_OUTCOME_UNKNOWN} Google Calendar may already have this event. Check it there and clear this item before you publish it again"
    );
    if !detail.is_empty() {
        message = format!("{message}: {detail}");
    }
    CalendarSyncState {
        status: CalendarSyncStatus::Error,
        message: Some(message),
        event_id: None,
        destination: Some(destination.to_string()),
    }
}

pub(crate) fn is_unconfirmed(state: &CalendarSyncState) -> bool {
    state.status == CalendarSyncStatus::Error
        && state
            .message
            .as_deref()
            .is_some_and(|message| message.starts_with(PROVIDER_OUTCOME_UNKNOWN))
}

/// Show what the entries know. A created event marks its item as published
/// while the item still asks for one; an unknown one holds its item with the
/// block that was sent, or is listed on its own when the plan has no such item.
pub(crate) fn overlay(work: &Path, snapshot: &mut TodaySnapshot, entries: &[InsertEntry]) {
    snapshot.unconfirmed_events.clear();
    for entry in entries {
        if is_running(work, &snapshot.logical_day, entry) {
            continue;
        }
        let event = &entry.event;
        let current = current_ref(snapshot, &event.item_ref);
        let item = snapshot.plan.as_mut().and_then(|plan| {
            plan.items_mut()
                .find(|item| item.item_ref == event.item_ref || item.item_ref == current)
        });
        let state = match &entry.result {
            InsertResult::Created { event_id } => {
                let Some(item) = item.filter(|item| {
                    item.calendar_sync.status == CalendarSyncStatus::Selected
                        || is_unconfirmed(&item.calendar_sync)
                }) else {
                    continue;
                };
                item.proposed_block = Some(event.block.clone());
                item.calendar_sync = CalendarSyncState {
                    status: CalendarSyncStatus::Synced,
                    message: None,
                    event_id: Some(event_id.clone()),
                    destination: Some(event.destination.clone()),
                };
                continue;
            }
            InsertResult::Pending => unconfirmed_state(&event.destination, ""),
            InsertResult::Unknown { detail } => unconfirmed_state(&event.destination, detail),
        };
        match item {
            Some(item) => {
                item.proposed_block = Some(event.block.clone());
                item.calendar_sync = state;
            }
            None => snapshot.unconfirmed_events.push(event.clone()),
        }
    }
}

/// `overlay` for a snapshot that is only shown. An unreadable file does not
/// keep the day from opening; publishing refuses and names it.
pub(crate) fn present(work: &Path, snapshot: &mut TodaySnapshot) {
    if let Ok(entries) = load(work, &snapshot.logical_day) {
        overlay(work, snapshot, &entries);
    }
}

/// Take out the entries the person clears with `item_ref`. The entry of a
/// running insert stays: its result is not known yet.
pub(crate) fn clear(
    work: &Path,
    snapshot: &TodaySnapshot,
    entries: &mut Vec<InsertEntry>,
    item_ref: &PlanItemRef,
) -> bool {
    let before = entries.len();
    entries.retain(|entry| {
        is_running(work, &snapshot.logical_day, entry) || !belongs_to(snapshot, entry, item_ref)
    });
    entries.len() != before
}
