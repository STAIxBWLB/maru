// Maru Calendar sync — one-way reconcile of timed notes to the configured
// Google calendar (issue #316).
//
// The markdown note is the source of truth: every note under `tasks/` and
// `calendar/` carrying `calendarStart` (optionally `calendarEnd`, `timezone`)
// owns one remote event, keyed by the note's `calendarEventId`. A run diffs
// the notes against a small ledger (`.maru/today/calendar-sync.json`, keyed
// by event id, holding the last synced payload) and enqueues `calendarUpsert`
// / `calendarDelete` records into the Google outbox, then drains them. Retry
// backoff, auth blocking, crash recovery and the id-before-write-back order
// are therefore the same mechanism Google Tasks already uses (today_outbox).
//
// Two triggers, one entry point: `calendar_sync_run` is what the
// `maru calendar-sync` CLI (daily `.maru/jobs.json` job) and the IPC command
// behind the Today "sync notes" button both call.
//
// Destination: `task_management.google.calendar.default_calendar` in
// `workspace.config.yaml`, resolved to the calendar id. There is no fallback;
// an unresolved destination is an error and calendars under `read_only` are
// refused, so the retired personal calendar can never be written by accident.
//
// Existence check: none is needed. A patch against an event that was deleted
// remotely answers 404/410, and so does a calendar this account can no longer
// open. The outbox therefore keeps the link and tells the person to restore
// access or to remove the event ID, which is what lets the next run insert the
// event again. The sync stays inside the declared `calendar.write` capability.
//
// A plan is only a proposal: `today_outbox/send_gate.rs` reads the note again
// right before each request and asks `note_still_plans` and `event_is_live`.
//
// Adoption: a note that already carries `calendarEventId` (imported by the
// task-management skill) but is unknown to the ledger is adopted without a
// provider call, trusting the backref. Notes whose `calendarId` names another
// calendar are never touched.
//
// ponytail: outbox claims are process-local (today_outbox ACTIVE_OUTBOX). The
// daily CLI run and an app-side drain in the same second could both claim one
// record and double-insert; add a file-lock claim in task_integrations_drain
// if that ever shows up in the ledger (two events, one note).

use crate::atomic_file::write_atomic;
use crate::frontmatter::{update_frontmatter_content, FrontmatterValue};
use crate::inbox_settings::workspace_config_path;
use crate::today::parse_timezone;
use crate::today_calendar::{
    parse_event_time, string_field, CalendarPublishReservation, COMMITMENT_ROOTS,
};
use crate::today_outbox::{
    blocking_insert, enqueue_record_locked, list_records, notes_naming, task_integrations_drain,
    CalendarPayload, OutboxOp, OutboxRecord, OutboxRecordDraft, OutboxStatus,
};
use crate::today_store::today_dir;
use crate::vault::{
    load_maruignore, matches_maruignore, normalize_existing_dir, parse_frontmatter,
};
use chrono::{DateTime, Duration};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

// --- Destination -------------------------------------------------------------

/// Calendar section of `workspace.config.yaml` (`task_management.google.calendar`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CalendarDestinations {
    pub default_key: Option<String>,
    /// Write destinations: config key → calendar id.
    pub calendars: BTreeMap<String, String>,
    /// Calendars that must never be written: config key → calendar id.
    pub read_only: BTreeMap<String, String>,
    /// `task_management.timezone`, the default for notes without `timezone`.
    pub timezone: Option<String>,
}

fn yaml_str(value: Option<&serde_yaml::Value>) -> Option<String> {
    value
        .and_then(serde_yaml::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToString::to_string)
}

impl CalendarDestinations {
    pub fn load(work: &Path) -> Result<Self, String> {
        let path = workspace_config_path(work);
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|err| format!("Cannot read workspace.config.yaml: {err}"))?;
        let yaml: serde_yaml::Value = serde_yaml::from_str(&raw)
            .map_err(|err| format!("Cannot parse workspace.config.yaml: {err}"))?;
        let task_management = yaml.get("task_management");
        let calendar = task_management
            .and_then(|value| value.get("google"))
            .and_then(|value| value.get("calendar"));
        let ids = |section: &str| -> BTreeMap<String, String> {
            calendar
                .and_then(|value| value.get(section))
                .and_then(serde_yaml::Value::as_mapping)
                .map(|mapping| {
                    mapping
                        .iter()
                        .filter_map(|(key, value)| {
                            Some((key.as_str()?.to_string(), yaml_str(value.get("id"))?))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok(Self {
            default_key: yaml_str(calendar.and_then(|value| value.get("default_calendar"))),
            calendars: ids("calendars"),
            read_only: ids("read_only"),
            timezone: yaml_str(task_management.and_then(|value| value.get("timezone"))),
        })
    }

    /// Destination calendar id for an optional override (a config key or a
    /// literal id). Never guesses: no configured default is an error, and a
    /// read-only calendar is refused whether named by key or by id.
    pub fn resolve(&self, requested: Option<&str>) -> Result<String, String> {
        let requested = requested.map(str::trim).filter(|text| !text.is_empty());
        let key_or_id = match requested {
            Some(value) => value.to_string(),
            None => self.default_key.clone().ok_or_else(|| {
                "calendar_destination_unresolved: set task_management.google.calendar.default_calendar in workspace.config.yaml".to_string()
            })?,
        };
        if let Some(id) = self.calendars.get(&key_or_id) {
            return Ok(id.clone());
        }
        if let Some((key, id)) = self
            .read_only
            .iter()
            .find(|(key, id)| **key == key_or_id || **id == key_or_id)
        {
            return Err(format!(
                "calendar_destination_read_only: {key} ({id}) is not a write destination"
            ));
        }
        if requested.is_none() {
            return Err(format!(
                "calendar_destination_unresolved: default_calendar '{key_or_id}' has no task_management.google.calendar.calendars entry"
            ));
        }
        Ok(key_or_id)
    }

    fn default_timezone(&self) -> Result<Tz, String> {
        self.timezone
            .as_deref()
            .map_or(Ok(chrono_tz::UTC), parse_timezone)
    }

    /// A note's `calendarId` (key or id) names the destination calendar.
    fn is_destination(&self, calendar: &str, destination: &str) -> bool {
        let calendar = calendar.trim();
        calendar == destination
            || self
                .calendars
                .get(calendar)
                .is_some_and(|id| id == destination)
    }
}

// --- Ledger --------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LedgerEntry {
    pub rel_path: String,
    pub calendar_id: String,
    pub payload: CalendarPayload,
    pub synced_at: String,
}

/// Last synced payload per event id. Tiny, rewritten whole; keyed by event id
/// so a note that moves buckets (active → archive) keeps its event.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Ledger {
    pub schema: u32,
    #[serde(default)]
    pub events: BTreeMap<String, LedgerEntry>,
}

impl Default for Ledger {
    fn default() -> Self {
        Self {
            schema: 1,
            events: BTreeMap::new(),
        }
    }
}

pub(crate) fn ledger_path(work: &Path) -> PathBuf {
    today_dir(work).join("calendar-sync.json")
}

pub(crate) fn load_ledger(work: &Path) -> Result<Ledger, String> {
    let path = ledger_path(work);
    if !path.is_file() {
        return Ok(Ledger::default());
    }
    let raw = fs::read_to_string(&path)
        .map_err(|err| format!("Cannot read calendar sync ledger: {err}"))?;
    serde_json::from_str(&raw).map_err(|err| format!("Cannot parse calendar sync ledger: {err}"))
}

fn save_ledger(work: &Path, ledger: &Ledger) -> Result<(), String> {
    let path = ledger_path(work);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Cannot create calendar sync ledger dir: {err}"))?;
    }
    let raw = serde_json::to_string_pretty(ledger)
        .map_err(|err| format!("Cannot encode calendar sync ledger: {err}"))?;
    write_atomic(&path, raw.as_bytes())
}

// --- Drain settlement (called by today_outbox) ---------------------------------

fn note_frontmatter(raw: &str) -> JsonValue {
    crate::tasks::normalize_task_frontmatter_aliases(crate::tasks::yaml_to_json(
        &parse_frontmatter(raw).meta,
    ))
}

/// The event a note names, in either spelling.
pub(crate) fn event_id_of(frontmatter: &JsonValue) -> Option<String> {
    string_field(frontmatter, &["calendarEventId", "calendar_event_id"]).map(ToString::to_string)
}

/// After a successful insert/patch: put `calendarEventId`/`calendarId` on the
/// note (fill only what is missing; a note pointing at a different event is a
/// conflict, not a winner to pick) and record the payload in the ledger.
pub(crate) fn write_back_event_id(work: &Path, record: &OutboxRecord) -> Result<(), String> {
    let path = work.join(&record.task_path);
    let raw = fs::read_to_string(&path).map_err(|err| format!("Cannot read note: {err}"))?;
    let frontmatter = note_frontmatter(&raw);
    let existing = event_id_of(&frontmatter);
    if let Some(existing) = &existing {
        if existing != &record.google_task_id {
            return Err(format!(
                "note_relinked: note points at {existing}, record at {}",
                record.google_task_id
            ));
        }
    }
    let mut updated = raw.clone();
    if existing.is_none() {
        updated = update_frontmatter_content(
            &updated,
            "calendarEventId",
            Some(FrontmatterValue::String(record.google_task_id.clone())),
        )?;
    }
    if let Some(calendar) = &record.calendar_id {
        if string_field(&frontmatter, &["calendarId", "calendar_id"]).is_none() {
            updated = update_frontmatter_content(
                &updated,
                "calendarId",
                Some(FrontmatterValue::String(calendar.clone())),
            )?;
        }
    }
    if updated != raw {
        write_atomic(&path, updated.as_bytes())?;
    }
    remember_event(work, record, &record.task_path)
}

/// Record in the ledger what Google now holds for the event, and which note
/// names it.
pub(crate) fn remember_event(
    work: &Path,
    record: &OutboxRecord,
    rel_path: &str,
) -> Result<(), String> {
    let Some(payload) = &record.calendar else {
        return Ok(());
    };
    let mut ledger = load_ledger(work)?;
    ledger.events.insert(
        record.google_task_id.clone(),
        LedgerEntry {
            rel_path: rel_path.to_string(),
            calendar_id: record.calendar_id.clone().unwrap_or_default(),
            payload: payload.clone(),
            synced_at: record.updated_at.clone(),
        },
    );
    save_ledger(work, &ledger)
}

/// After a successful (or already-gone) delete: clear the note's backref when
/// the note still exists and still points at this event, and forget the event.
pub(crate) fn settle_deleted_event(work: &Path, record: &OutboxRecord) -> Result<(), String> {
    let path = work.join(&record.task_path);
    if path.is_file() {
        let raw = fs::read_to_string(&path).map_err(|err| format!("Cannot read note: {err}"))?;
        let frontmatter = note_frontmatter(&raw);
        if event_id_of(&frontmatter).as_deref() == Some(record.google_task_id.as_str()) {
            let mut updated = raw.clone();
            for key in [
                "calendarEventId",
                "calendar_event_id",
                "calendarId",
                "calendar_id",
            ] {
                updated = update_frontmatter_content(&updated, key, None)?;
            }
            if updated != raw {
                write_atomic(&path, updated.as_bytes())?;
            }
        }
    }
    let mut ledger = load_ledger(work)?;
    if ledger.events.remove(&record.google_task_id).is_some() {
        save_ledger(work, &ledger)?;
    }
    Ok(())
}

/// Whether the note at `path` still names this event, in either spelling that
/// `scan_notes` reads. A missing note names nothing.
pub(crate) fn note_names_event(path: &Path, event_id: &str) -> Result<bool, String> {
    match fs::read_to_string(path) {
        Ok(raw) => Ok(event_id_of(&note_frontmatter(&raw)).as_deref() == Some(event_id)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("write_back_failed: Cannot read note: {err}")),
    }
}

// --- Scan ------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct TimedNote {
    rel_path: String,
    calendar_id: Option<String>,
    event_id: Option<String>,
    cancelled: bool,
    payload: CalendarPayload,
}

#[derive(Debug, Default)]
struct Scan {
    /// Notes with a parseable `calendarStart`, `tasks/` before `calendar/`.
    timed: Vec<TimedNote>,
    /// Every note carrying a `calendarEventId`, timed or not: event id → paths.
    backrefs: HashMap<String, Vec<String>>,
}

/// The event a note asks for, or `None` when it carries no usable start time.
fn timed_note(rel_path: &str, frontmatter: &JsonValue, default_tz: Tz) -> Option<TimedNote> {
    let start_raw = string_field(frontmatter, &["calendarStart", "calendar_start"])?;
    let note_tz = string_field(frontmatter, &["timezone"])
        .and_then(|iana| parse_timezone(iana).ok())
        .unwrap_or(default_tz);
    let start = parse_event_time(start_raw, note_tz)?;
    let end = string_field(frontmatter, &["calendarEnd", "calendar_end"])
        .and_then(|value| parse_event_time(value, note_tz))
        .filter(|end| *end > start)
        .unwrap_or(start + Duration::hours(1));
    let summary = string_field(frontmatter, &["title"])
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            Path::new(rel_path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("event")
                .to_string()
        });
    Some(TimedNote {
        rel_path: rel_path.to_string(),
        calendar_id: string_field(frontmatter, &["calendarId", "calendar_id"])
            .map(ToString::to_string),
        event_id: event_id_of(frontmatter),
        cancelled: string_field(frontmatter, &["status"])
            .is_some_and(|status| status.eq_ignore_ascii_case("cancelled")),
        payload: CalendarPayload {
            summary,
            start_iso: start.to_rfc3339(),
            end_iso: end.to_rfc3339(),
            time_zone: note_tz.name().to_string(),
        },
    })
}

/// Whether any note still wants this event: timed and not cancelled, in any
/// calendar and also when `.maruignore` hides the note from the sync. `Err`
/// lists the notes that may name the event but cannot be read.
pub(crate) fn event_is_live(work: &Path, event_id: &str) -> Result<bool, Vec<String>> {
    let found = notes_naming(work, OutboxOp::CalendarDelete, "", event_id);
    // The time zone does not decide whether a start time can be read.
    let live = found.notes.iter().any(|note| {
        timed_note(&note.rel_path, &note.header, chrono_tz::UTC).is_some_and(|note| !note.cancelled)
    });
    if !live && !found.unclear.is_empty() {
        return Err(found.unclear);
    }
    Ok(live)
}

/// Whether the sync would plan exactly this queued upsert from the note as it
/// is now.
pub(crate) fn note_still_plans(
    work: &Path,
    record: &OutboxRecord,
    frontmatter: &JsonValue,
) -> Result<bool, String> {
    let destinations = CalendarDestinations::load(work)?;
    let tz = destinations.default_timezone()?;
    if matches_maruignore(Path::new(&record.task_path), &load_maruignore(work)) {
        return Ok(false);
    }
    let destination = record.calendar_id.as_deref().unwrap_or_default();
    Ok(
        timed_note(&record.task_path, frontmatter, tz).is_some_and(|note| {
            !note.cancelled
                && note
                    .calendar_id
                    .as_deref()
                    .is_none_or(|calendar| destinations.is_destination(calendar, destination))
                && note.event_id.as_deref().unwrap_or_default() == record.google_task_id
                && Some(&note.payload) == record.calendar.as_ref()
        }),
    )
}

fn scan_notes(work: &Path, default_tz: Tz) -> Result<Scan, String> {
    let ignore_patterns = load_maruignore(work);
    let mut scan = Scan::default();
    for root in COMMITMENT_ROOTS {
        let root_path = work.join(root);
        if !root_path.is_dir() {
            continue;
        }
        let mut entries: Vec<PathBuf> = WalkDir::new(&root_path)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| entry.into_path())
            .filter(|path| {
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            })
            .collect();
        entries.sort();
        for path in entries {
            let rel_path = path
                .strip_prefix(work)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if matches_maruignore(Path::new(&rel_path), &ignore_patterns) {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            let frontmatter = note_frontmatter(&raw);
            if let Some(id) = event_id_of(&frontmatter) {
                scan.backrefs.entry(id).or_default().push(rel_path.clone());
            }
            scan.timed
                .extend(timed_note(&rel_path, &frontmatter, default_tz));
        }
    }
    Ok(scan)
}

// --- Reconcile ---------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarSyncChange {
    pub rel_path: String,
    /// `insert` | `patch` | `delete` | `adopt` | `skipForeign` | `pending`
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarSyncOutcome {
    pub destination: String,
    pub dry_run: bool,
    /// Timed notes considered.
    pub scanned: usize,
    /// Ops planned this run (enqueued unless `dry_run`).
    pub inserts: usize,
    pub patches: usize,
    pub deletes: usize,
    /// Backrefs adopted into the ledger without a provider call.
    pub adopted: usize,
    pub unchanged: usize,
    /// Notes whose `calendarId` names another calendar; never touched.
    pub skipped_foreign: usize,
    /// Notes with an outbox record still in flight; not re-planned.
    pub pending: usize,
    /// Outbox drain totals for this run (all due records, calendar or tasks).
    pub drained: usize,
    pub failed: usize,
    pub blocked: usize,
    /// The part of `blocked` that Google may already have received.
    pub unconfirmed: usize,
    pub changes: Vec<CalendarSyncChange>,
}

fn upsert_draft(note: &TimedNote, destination: &str, event_id: Option<&str>) -> OutboxRecordDraft {
    OutboxRecordDraft {
        op: OutboxOp::CalendarUpsert,
        task_path: note.rel_path.clone(),
        google_task_id: event_id.unwrap_or_default().to_string(),
        google_task_list_id: None,
        payload: None,
        status: OutboxStatus::Ready,
        web_action_id: None,
        calendar_id: Some(destination.to_string()),
        calendar: Some(note.payload.clone()),
    }
}

/// Reconcile every timed note with the destination calendar, then drain the
/// outbox. Idempotent: a second run over an unchanged note set plans nothing.
/// `dry_run` reports the plan and writes nothing (no ledger, no records, no
/// provider calls).
pub fn calendar_sync_run(
    work_path: String,
    destination: Option<String>,
    gws_path: Option<String>,
    now_iso: String,
    dry_run: bool,
) -> Result<CalendarSyncOutcome, String> {
    let work = normalize_existing_dir(&work_path)?;
    DateTime::parse_from_rfc3339(&now_iso)
        .map_err(|err| format!("now_iso must be RFC3339: {err}"))?;
    let _reservation = CalendarPublishReservation::acquire(&work)?;
    let destinations = CalendarDestinations::load(&work)?;
    let destination = destinations.resolve(destination.as_deref())?;
    let tz = destinations.default_timezone()?;
    let workspace = (!dry_run)
        .then(|| crate::atask_lock::AtaskWorkspaceLock::acquire(&work))
        .transpose()?;
    let scan = scan_notes(&work, tz)?;
    let mut ledger = load_ledger(&work)?;
    let records = list_records(&work)?;
    let in_flight: Vec<&OutboxRecord> = records
        .iter()
        .filter(|record| record.op.is_calendar() && record.status != OutboxStatus::Synced)
        .collect();
    let pending_paths: HashSet<&str> = in_flight
        .iter()
        .map(|record| record.task_path.as_str())
        .collect();
    let pending_events: HashSet<&str> = in_flight
        .iter()
        .map(|record| record.google_task_id.as_str())
        .filter(|id| !id.is_empty())
        .collect();

    let mut outcome = CalendarSyncOutcome {
        destination: destination.clone(),
        dry_run,
        ..CalendarSyncOutcome::default()
    };
    let mut drafts: Vec<OutboxRecordDraft> = Vec::new();
    let mut ledger_dirty = false;
    let mut live_events: HashSet<String> = HashSet::new();
    let mut change = |rel_path: &str, action: &str, event_id: Option<&str>| {
        outcome.changes.push(CalendarSyncChange {
            rel_path: rel_path.to_string(),
            action: action.to_string(),
            event_id: event_id.map(ToString::to_string),
        });
    };

    for note in &scan.timed {
        outcome.scanned += 1;
        if let Some(calendar) = &note.calendar_id {
            if !destinations.is_destination(calendar, &destination) {
                outcome.skipped_foreign += 1;
                change(&note.rel_path, "skipForeign", note.event_id.as_deref());
                continue;
            }
        }
        if note.cancelled {
            // Not live: the sweep below deletes its event if the ledger knows it.
            continue;
        }
        if pending_paths.contains(note.rel_path.as_str())
            || (note.event_id.is_none()
                && blocking_insert(
                    &work,
                    &records,
                    OutboxOp::CalendarUpsert,
                    &note.rel_path,
                    None,
                )
                .is_some())
        {
            outcome.pending += 1;
            change(&note.rel_path, "pending", note.event_id.as_deref());
            continue;
        }
        match &note.event_id {
            Some(id) => {
                // ponytail: a task note and its calendar/ receipt can share one
                // event id; tasks/ sorts first and wins, the receipt is a no-op.
                if !live_events.insert(id.clone()) {
                    outcome.unchanged += 1;
                    continue;
                }
                match ledger.events.get(id) {
                    Some(entry) if entry.payload == note.payload => {
                        outcome.unchanged += 1;
                        let ledger_path_alive = scan
                            .backrefs
                            .values()
                            .flatten()
                            .any(|path| *path == entry.rel_path);
                        if entry.rel_path != note.rel_path && !ledger_path_alive {
                            // The note moved (e.g. active → archive); follow it.
                            if let Some(entry) = ledger.events.get_mut(id) {
                                entry.rel_path = note.rel_path.clone();
                                ledger_dirty = true;
                            }
                        }
                    }
                    Some(_) => {
                        outcome.patches += 1;
                        change(&note.rel_path, "patch", Some(id));
                        drafts.push(upsert_draft(note, &destination, Some(id)));
                    }
                    None => {
                        outcome.adopted += 1;
                        change(&note.rel_path, "adopt", Some(id));
                        ledger.events.insert(
                            id.clone(),
                            LedgerEntry {
                                rel_path: note.rel_path.clone(),
                                calendar_id: destination.clone(),
                                payload: note.payload.clone(),
                                synced_at: now_iso.clone(),
                            },
                        );
                        ledger_dirty = true;
                    }
                }
            }
            None => {
                outcome.inserts += 1;
                change(&note.rel_path, "insert", None);
                drafts.push(upsert_draft(note, &destination, None));
            }
        }
    }

    // Sweep: a ledger event no live timed note claims any more (times removed,
    // note cancelled or deleted) is deleted remotely and its backref cleared.
    for (event_id, entry) in &ledger.events {
        if live_events.contains(event_id)
            || pending_events.contains(event_id.as_str())
            // A note that cannot be read does not stop the plan: the delete
            // waits in the queue, where its error names that note.
            || event_is_live(&work, event_id).unwrap_or(false)
        {
            continue;
        }
        let rel_path = scan
            .backrefs
            .get(event_id)
            .and_then(|paths| paths.first())
            .cloned()
            .unwrap_or_else(|| entry.rel_path.clone());
        outcome.deletes += 1;
        change(&rel_path, "delete", Some(event_id));
        drafts.push(OutboxRecordDraft {
            op: OutboxOp::CalendarDelete,
            task_path: rel_path,
            google_task_id: event_id.clone(),
            google_task_list_id: None,
            payload: None,
            status: OutboxStatus::Ready,
            web_action_id: None,
            calendar_id: Some(entry.calendar_id.clone()),
            calendar: None,
        });
    }

    let Some(workspace) = workspace else {
        return Ok(outcome);
    };
    if ledger_dirty {
        save_ledger(&work, &ledger)?;
    }
    for draft in drafts {
        enqueue_record_locked(&workspace, &work, draft, &now_iso)?;
    }
    drop(workspace);
    let drain = task_integrations_drain(work_path, now_iso, gws_path)?;
    outcome.drained = drain.drained;
    outcome.failed = drain.failed;
    outcome.blocked = drain.blocked;
    outcome.unconfirmed = drain.unconfirmed;
    Ok(outcome)
}

// --- CLI -----------------------------------------------------------------------------

pub(crate) const CALENDAR_SYNC_USAGE: &str =
    "maru calendar-sync [--work <path>] [--destination <key-or-id>] [--gws <path>] [--dry-run] [--json]";

/// Human report of one run: header, the changes table, the counts and a
/// summary line (cli-output v1 layout).
pub(crate) fn render_calendar_sync(
    style: &crate::cli_output::Style,
    outcome: &CalendarSyncOutcome,
    problems: &[ProblemRecord],
    work: &Path,
) -> String {
    use crate::cli_output::Marker;
    let context = if outcome.dry_run { "dry run" } else { "" };
    let mut text = style.header(
        &format!("maru calendar-sync {}", outcome.destination),
        Some(context),
    );
    if !outcome.changes.is_empty() {
        let count = outcome.changes.len().to_string();
        text.push_str(&format!("\n\n{}", style.section("Changes", Some(&count))));
        let rows: Vec<Vec<String>> = outcome
            .changes
            .iter()
            .map(|change| {
                vec![
                    change.action.clone(),
                    change.event_id.clone().unwrap_or_default(),
                    change.rel_path.clone(),
                ]
            })
            .collect();
        text.push('\n');
        text.push_str(&style.table(&["action", "event", "note"], &rows));
    }
    let counts = [
        ("Scanned", outcome.scanned),
        ("Insert", outcome.inserts),
        ("Patch", outcome.patches),
        ("Delete", outcome.deletes),
        ("Adopt", outcome.adopted),
        ("Unchanged", outcome.unchanged),
        ("Foreign", outcome.skipped_foreign),
        ("Pending", outcome.pending),
        ("Drained", outcome.drained),
    ];
    let rows: Vec<(&str, String)> = counts
        .iter()
        .map(|(key, value)| (*key, value.to_string()))
        .collect();
    text.push_str(&format!(
        "\n\n{}\n{}",
        style.section("Counts", None),
        style.rows(&rows)
    ));
    let problem_count = outcome.failed + outcome.blocked;
    text.push_str("\n\n");
    if problem_count == 0 {
        text.push_str(&style.summary(0, 0, outcome.drained));
    } else {
        // The outbox can also contain failures from earlier attempts. Label the
        // section accordingly and inspect it without repeating provider writes.
        let mut attention = format!(
            "\n\n{}",
            style.section(
                "Attention",
                Some(&format!(
                    "{} unresolved {}",
                    problems.len(),
                    if problems.len() == 1 {
                        "record"
                    } else {
                        "records"
                    }
                ))
            )
        );
        for problem in problems {
            let marker = if problem.blocked {
                Marker::Warn
            } else {
                Marker::Fail
            };
            attention.push('\n');
            attention.push_str(&style.bullet(
                marker,
                &format!(
                    "{}: {} ({})",
                    problem.state,
                    crate::cli_output::sanitize_terminal_text(&problem.error),
                    crate::cli_output::sanitize_terminal_text(&problem.task_path)
                ),
            ));
        }
        if problems.is_empty() {
            attention.push('\n');
            attention.push_str(&style.bullet(
                Marker::Unknown,
                &format!(
                    "the outbox records were not readable; see {}",
                    work.join(".maru/today/outbox").display()
                ),
            ));
        }
        attention.push('\n');
        attention.push_str(&style.next_step(&format!(
            "Inspect {} before retrying",
            work.join(".maru/today/outbox").display()
        )));
        if let Some(offset) = text.find("\n\n") {
            text.insert_str(offset, &attention);
        } else {
            text.push_str(&attention);
        }
        text.push_str(&style.summary(outcome.failed, outcome.blocked, outcome.drained));
    }
    text
}

/// A failed or blocked outbox record as the human report lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProblemRecord {
    pub state: &'static str,
    pub blocked: bool,
    pub error: String,
    pub task_path: String,
}

/// The outbox records left failed or blocked, read-only, for the report.
fn problem_records(work: &Path) -> Vec<ProblemRecord> {
    let Ok(records) = crate::today_outbox::list_records(work) else {
        return Vec::new();
    };
    records
        .into_iter()
        .filter_map(|record| {
            let (state, blocked) = match record.status {
                OutboxStatus::AuthBlocked => ("blocked", true),
                OutboxStatus::RetryNeeded => ("failed", false),
                _ => return None,
            };
            Some(ProblemRecord {
                state,
                blocked,
                error: record
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "no error recorded".to_string()),
                task_path: record.task_path.clone(),
            })
        })
        .collect()
}

/// `maru calendar-sync`: the daily job's entry point. Exit 0 when nothing
/// failed or blocked, 1 otherwise, 2 on usage errors.
pub(crate) fn run_calendar_sync(args: &[String]) -> i32 {
    let mut work: Option<String> = None;
    let mut destination: Option<String> = None;
    let mut gws: Option<String> = None;
    let mut dry_run = false;
    let mut json = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            "--json" => json = true,
            "--work" | "--destination" | "--gws" => {
                let Some(value) = iter.next() else {
                    return crate::cli_output::usage_error(
                        &format!("{arg} requires a value"),
                        CALENDAR_SYNC_USAGE,
                        "calendar-sync",
                    );
                };
                match arg.as_str() {
                    "--work" => work = Some(value.clone()),
                    "--destination" => destination = Some(value.clone()),
                    _ => gws = Some(value.clone()),
                }
            }
            other => {
                return crate::cli_output::usage_error(
                    &format!("unknown option: {other}"),
                    CALENDAR_SYNC_USAGE,
                    "calendar-sync",
                );
            }
        }
    }
    let work = match work {
        Some(work) => work,
        None => match std::env::current_dir() {
            Ok(path) => path.to_string_lossy().to_string(),
            Err(err) => {
                return crate::cli_output::fail(&format!(
                    "calendar-sync: cannot read the current directory: {err}; \
                     change to the workspace folder or pass --work with its path"
                ));
            }
        },
    };
    let now_iso = chrono::Local::now().to_rfc3339();
    let work_for_report = match normalize_existing_dir(&work) {
        Ok(path) => path,
        Err(err) => return crate::cli_output::fail(&format!("calendar-sync: {err}")),
    };
    match calendar_sync_run(work, destination, gws, now_iso, dry_run) {
        Ok(outcome) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&outcome).unwrap_or_default()
                );
            } else {
                println!(
                    "{}",
                    render_calendar_sync(
                        &crate::cli_output::stdout_style(),
                        &outcome,
                        &if outcome.failed + outcome.blocked > 0 {
                            problem_records(&work_for_report)
                        } else {
                            Vec::new()
                        },
                        &work_for_report,
                    )
                );
            }
            if outcome.failed == 0 && outcome.blocked == 0 {
                0
            } else {
                1
            }
        }
        Err(err) => crate::cli_output::fail(&format!("calendar-sync: {err}")),
    }
}

pub mod ipc {
    use super::*;
    #[tauri::command]
    pub async fn calendar_sync_run(
        work_path: String,
        destination: Option<String>,
        gws_path: Option<String>,
        now_iso: String,
        dry_run: bool,
    ) -> Result<CalendarSyncOutcome, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            crate::atomic_file::PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:calendar_sync_run",
            );
            super::calendar_sync_run(work_path, destination, gws_path, now_iso, dry_run)
        })
        .await
        .map_err(|err| format!("calendar_sync_run_task_failed: {err}"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::today_outbox::{read_task_integrations, task_integrations_retry};

    const NOW: &str = "2026-07-21T09:00:00+09:00";
    const CHU_AIO: &str = "c_chuaio@group.calendar.google.com";
    const CONFIG: &str = "task_management:\n  timezone: Asia/Seoul\n  google:\n    calendar:\n      default_calendar: chu_aio\n      calendars:\n        chu_aio: { id: c_chuaio@group.calendar.google.com, label: CHU-AIO }\n      read_only:\n        chu_rise: { id: c_rise@group.calendar.google.com, label: CHU-RISE }\n        primary: { id: hello@example.com, label: Primary }\n";

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }

    fn fixture() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join(".maru")).unwrap();
        write(&tmp.path().join("workspace.config.yaml"), CONFIG);
        tmp
    }

    /// Fake gws that logs argv and answers a fixed event id.
    fn fake_gws(dir: &Path, name: &str, event_id: &str) -> (PathBuf, PathBuf) {
        let log = dir.join(format!("{name}.log"));
        let bin = dir.join(name);
        crate::test_support::write_executable_fixture(
            &bin,
            format!(
                "#!/bin/sh\necho \"$@\" >> {}\necho '{{\"id\":\"{event_id}\"}}'\nexit 0\n",
                log.display()
            ),
            0o755,
        )
        .unwrap();
        (bin, log)
    }

    fn run(tmp: &tempfile::TempDir, gws: &Path, now: &str) -> CalendarSyncOutcome {
        run_to(tmp, None, gws, now)
    }

    fn run_to(
        tmp: &tempfile::TempDir,
        destination: Option<&str>,
        gws: &Path,
        now: &str,
    ) -> CalendarSyncOutcome {
        calendar_sync_run(
            tmp.path().to_string_lossy().to_string(),
            destination.map(ToString::to_string),
            Some(gws.to_string_lossy().to_string()),
            now.to_string(),
            false,
        )
        .unwrap()
    }

    fn count(log: &Path, needle: &str) -> usize {
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains(needle))
            .count()
    }

    fn note(tmp: &tempfile::TempDir, rel: &str) -> String {
        fs::read_to_string(tmp.path().join(rel)).unwrap()
    }

    const FOCUS: &str =
        "---\ntitle: 집중 작업\ncalendarStart: 2026-07-21T10:00\ncalendarEnd: 2026-07-21T11:00\n---\n# Body\n";

    fn failing_gws(tmp: &tempfile::TempDir, name: &str, script: String) -> PathBuf {
        let bin = tmp.path().join(name);
        crate::test_support::write_executable_fixture(&bin, script, 0o755).unwrap();
        bin
    }

    fn records(tmp: &tempfile::TempDir) -> Vec<OutboxRecord> {
        read_task_integrations(tmp.path().to_string_lossy().to_string()).unwrap()
    }

    #[test]
    fn a_404_on_an_event_update_keeps_the_link_until_the_person_decides() {
        let gone = crate::today_outbox::tests::gws_failure_script(404, "gone");
        // Both spellings that the scan reads.
        for key in ["calendarEventId", "calendar_event_id"] {
            let tmp = fixture();
            let rel = "tasks/active/focus.md";
            write(&tmp.path().join(rel), FOCUS);
            let (first, _) = fake_gws(tmp.path(), "gws-first", "evt-old");
            run(&tmp, &first, NOW);
            let edited = note(&tmp, rel)
                .replace("T11:00", "T11:30")
                .replace("calendarEventId", key);
            write(&tmp.path().join(rel), &edited);

            let gone = failing_gws(&tmp, "gws-gone", gone.clone());
            for now in ["2026-07-21T09:10:00+09:00", "2026-07-21T09:30:00+09:00"] {
                let outcome = run(&tmp, &gone, now);
                assert_eq!(
                    (outcome.failed, outcome.deletes, outcome.inserts),
                    (1, 0, 0)
                );
                assert_eq!(note(&tmp, rel), edited);
            }
            let held: Vec<_> = records(&tmp)
                .into_iter()
                .filter(|record| record.status != OutboxStatus::Synced)
                .collect();
            assert_eq!(held.len(), 1);
            assert_eq!(held[0].status, OutboxStatus::RetryNeeded);
            assert_eq!(held[0].google_task_id, "evt-old");
            let error = held[0].last_error.as_deref().unwrap();
            assert!(error.starts_with("calendar_event_unavailable"), "{error}");

            // The person removes the ID: the event is added again, once.
            write(
                &tmp.path().join(rel),
                &edited.replace(&format!("{key}: evt-old\n"), ""),
            );
            run(&tmp, &gone, "2026-07-21T12:00:00+09:00");
            let (second, log) = fake_gws(tmp.path(), "gws-second", "evt-new");
            for now in ["2026-07-21T13:00:00+09:00", "2026-07-21T14:00:00+09:00"] {
                run(&tmp, &second, now);
            }
            assert_eq!(count(&log, "events insert"), 1, "{key}");
            assert!(note(&tmp, rel).contains("calendarEventId: evt-new"));
        }
    }

    #[test]
    fn a_404_for_a_moved_note_drops_only_the_update() {
        let tmp = fixture();
        let (from, to) = ("tasks/active/focus.md", "tasks/backlog/focus.md");
        write(&tmp.path().join(from), FOCUS);
        let (first, _) = fake_gws(tmp.path(), "gws-first", "evt-old");
        run(&tmp, &first, NOW);
        let edited = note(&tmp, from).replace("T11:00", "T11:30");
        write(&tmp.path().join(from), &edited);
        let down = failing_gws(
            &tmp,
            "gws-down",
            crate::today_outbox::tests::gws_failure_script(503, "down"),
        );
        run(&tmp, &down, "2026-07-21T09:10:00+09:00");
        fs::remove_file(tmp.path().join(from)).unwrap();
        write(&tmp.path().join(to), &edited);

        let gone = failing_gws(
            &tmp,
            "gws-gone",
            crate::today_outbox::tests::gws_failure_script(404, "gone"),
        );
        let outcome = run(&tmp, &gone, "2026-07-21T09:30:00+09:00");
        assert_eq!(outcome.deletes, 0);
        assert_eq!(note(&tmp, to), edited);
        assert!(load_ledger(tmp.path())
            .unwrap()
            .events
            .contains_key("evt-old"));
    }

    #[test]
    fn a_sync_to_one_calendar_keeps_the_events_of_live_notes_in_another() {
        let tmp = fixture();
        let rel = "tasks/active/focus.md";
        write(&tmp.path().join(rel), FOCUS);
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
        run_to(&tmp, Some("other@group.calendar.google.com"), &gws, NOW);
        let outcome = run(&tmp, &gws, "2026-07-21T09:10:00+09:00");
        assert_eq!((outcome.skipped_foreign, outcome.deletes), (1, 0));
        assert_eq!(count(&log, "events delete"), 0);
        assert!(note(&tmp, rel).contains("calendarEventId: evt-1"));

        // Its event still goes when the note does.
        fs::remove_file(tmp.path().join(rel)).unwrap();
        run(&tmp, &gws, "2026-07-21T09:20:00+09:00");
        assert_eq!(count(&log, "events delete"), 1);
        let calls = fs::read_to_string(&log).unwrap();
        let delete = calls.lines().find(|call| call.contains("events delete"));
        assert!(
            delete.unwrap().contains("other@group.calendar.google.com"),
            "{calls}"
        );
    }

    #[test]
    fn a_lost_insert_reply_is_counted_apart_from_a_sign_in_problem() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let lost = crate::today_outbox::tests::gws_failure_script(500, "reply lost")
            .replace("synthetic", "internalError")
            .replace("exit 1", "exit 5");
        let outcome = run(&tmp, &failing_gws(&tmp, "gws-lost", lost), NOW);
        assert_eq!((outcome.blocked, outcome.unconfirmed), (1, 1));

        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let denied = crate::today_outbox::tests::gws_failure_script(401, "Invalid Credentials");
        let outcome = run(&tmp, &failing_gws(&tmp, "gws-401", denied), NOW);
        assert_eq!((outcome.blocked, outcome.unconfirmed), (1, 0));
    }

    #[test]
    fn calendar_sync_destination_comes_from_config_and_never_guesses() {
        let tmp = fixture();
        let destinations = CalendarDestinations::load(tmp.path()).unwrap();
        assert_eq!(destinations.resolve(None).unwrap(), CHU_AIO);
        assert_eq!(destinations.resolve(Some("chu_aio")).unwrap(), CHU_AIO);
        assert_eq!(destinations.resolve(Some(" chu_aio ")).unwrap(), CHU_AIO);
        // A literal id that is not read-only passes through.
        assert_eq!(
            destinations
                .resolve(Some("other@group.calendar.google.com"))
                .unwrap(),
            "other@group.calendar.google.com"
        );
        // Read-only calendars are refused by key and by id; "primary" included.
        for refused in ["primary", "hello@example.com", "chu_rise"] {
            let err = destinations.resolve(Some(refused)).unwrap_err();
            assert!(
                err.starts_with("calendar_destination_read_only"),
                "{refused}: {err}"
            );
        }
        // No config at all: no default, no guess.
        let bare = tempfile::tempdir().unwrap();
        let err = CalendarDestinations::load(bare.path())
            .unwrap()
            .resolve(None)
            .unwrap_err();
        assert!(err.starts_with("calendar_destination_unresolved"), "{err}");
        // A default key without a calendars entry is an error too.
        write(
            &bare.path().join("workspace.config.yaml"),
            "task_management:\n  google:\n    calendar:\n      default_calendar: ghost\n",
        );
        let err = CalendarDestinations::load(bare.path())
            .unwrap()
            .resolve(None)
            .unwrap_err();
        assert!(err.contains("ghost"), "{err}");
        // And a run against an unresolved destination fails before any provider call.
        let (gws, log) = fake_gws(bare.path(), "gws-never", "evt-x");
        write(&bare.path().join("tasks/active/focus.md"), FOCUS);
        let err = calendar_sync_run(
            bare.path().to_string_lossy().to_string(),
            None,
            Some(gws.to_string_lossy().to_string()),
            NOW.to_string(),
            false,
        )
        .unwrap_err();
        assert!(err.starts_with("calendar_destination_unresolved"), "{err}");
        assert!(!log.exists());
    }

    #[test]
    fn calendar_sync_inserts_once_and_is_idempotent() {
        let tmp = fixture();
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);

        let first = run(&tmp, &gws, NOW);
        assert_eq!((first.inserts, first.drained, first.failed), (1, 1, 0));
        assert_eq!(first.destination, CHU_AIO);
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("calendar events insert"));
        assert!(logged.contains(&format!(r#"{{"calendarId":"{CHU_AIO}"}}"#)));
        assert!(logged.contains(r#""summary":"집중 작업""#));
        assert!(logged.contains(r#""dateTime":"2026-07-21T10:00:00+09:00""#));
        assert!(logged.contains(r#""timeZone":"Asia/Seoul""#));
        let body = note(&tmp, "tasks/active/focus.md");
        assert!(body.contains("calendarEventId: evt-1"), "{body}");
        assert!(body.contains(&format!("calendarId: {CHU_AIO}")), "{body}");
        assert!(body.contains("# Body"));
        let ledger = load_ledger(tmp.path()).unwrap();
        assert_eq!(ledger.events["evt-1"].rel_path, "tasks/active/focus.md");

        let second = run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
        assert_eq!(second.inserts, 0);
        assert_eq!(second.patches, 0);
        assert_eq!(second.deletes, 0);
        assert_eq!(second.unchanged, 1);
        assert_eq!(count(&log, "events insert"), 1);
        assert_eq!(
            read_task_integrations(tmp.path().to_string_lossy().to_string())
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn calendar_sync_patches_when_times_change_and_keeps_event_id() {
        let tmp = fixture();
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        run(&tmp, &gws, NOW);

        let moved = note(&tmp, "tasks/active/focus.md").replace("T10:00", "T14:00");
        write(&tmp.path().join("tasks/active/focus.md"), &moved);
        let outcome = run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
        assert_eq!(
            (outcome.patches, outcome.inserts, outcome.drained),
            (1, 0, 1)
        );
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("calendar events patch"));
        assert!(logged.contains(r#""eventId":"evt-1""#));
        assert!(logged.contains(r#""dateTime":"2026-07-21T14:00:00+09:00""#));
        assert_eq!(count(&log, "events insert"), 1);
        assert!(note(&tmp, "tasks/active/focus.md").contains("calendarEventId: evt-1"));
        let ledger = load_ledger(tmp.path()).unwrap();
        assert_eq!(
            ledger.events["evt-1"].payload.start_iso,
            "2026-07-21T14:00:00+09:00"
        );

        // Moving the note between buckets keeps the event and follows the path.
        fs::create_dir_all(tmp.path().join("tasks/archive")).unwrap();
        fs::rename(
            tmp.path().join("tasks/active/focus.md"),
            tmp.path().join("tasks/archive/focus.md"),
        )
        .unwrap();
        let outcome = run(&tmp, &gws, "2026-07-21T09:10:00+09:00");
        assert_eq!(
            (outcome.patches, outcome.deletes, outcome.unchanged),
            (0, 0, 1)
        );
        assert_eq!(
            load_ledger(tmp.path()).unwrap().events["evt-1"].rel_path,
            "tasks/archive/focus.md"
        );
    }

    #[test]
    fn calendar_sync_deletes_when_times_removed_or_note_deleted() {
        let tmp = fixture();
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        run(&tmp, &gws, NOW);

        // Times removed: remote delete, backref cleared, ledger forgets it.
        let stripped = note(&tmp, "tasks/active/focus.md")
            .lines()
            .filter(|line| !line.starts_with("calendarStart") && !line.starts_with("calendarEnd"))
            .collect::<Vec<_>>()
            .join("\n");
        write(&tmp.path().join("tasks/active/focus.md"), &stripped);
        let outcome = run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
        assert_eq!((outcome.deletes, outcome.drained), (1, 1));
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("calendar events delete"));
        assert!(logged.contains(r#""eventId":"evt-1""#));
        let body = note(&tmp, "tasks/active/focus.md");
        assert!(!body.contains("calendarEventId"), "{body}");
        assert!(!body.contains("calendarId"), "{body}");
        assert!(body.contains("title: 집중 작업"));
        assert!(load_ledger(tmp.path()).unwrap().events.is_empty());

        // Note deleted outright: the ledger alone drives the delete.
        let (gws2, log2) = fake_gws(tmp.path(), "gws-two", "evt-2");
        write(
            &tmp.path().join("calendar/standup.md"),
            FOCUS.replace("집중 작업", "스탠드업").as_str(),
        );
        run(&tmp, &gws2, "2026-07-21T09:10:00+09:00");
        assert!(load_ledger(tmp.path())
            .unwrap()
            .events
            .contains_key("evt-2"));
        fs::remove_file(tmp.path().join("calendar/standup.md")).unwrap();
        let outcome = run(&tmp, &gws2, "2026-07-21T09:15:00+09:00");
        assert_eq!(outcome.deletes, 1);
        assert_eq!(count(&log2, "events delete"), 1);
        assert!(load_ledger(tmp.path()).unwrap().events.is_empty());

        // Cancelled notes count as removed too.
        write(&tmp.path().join("tasks/active/cancel.md"), FOCUS);
        run(&tmp, &gws2, "2026-07-21T09:20:00+09:00");
        let cancelled = note(&tmp, "tasks/active/cancel.md")
            .replace("---\ntitle", "---\nstatus: cancelled\ntitle");
        write(&tmp.path().join("tasks/active/cancel.md"), &cancelled);
        let outcome = run(&tmp, &gws2, "2026-07-21T09:25:00+09:00");
        assert_eq!(outcome.deletes, 1);
        assert!(!note(&tmp, "tasks/active/cancel.md").contains("calendarEventId"));
    }

    #[test]
    fn calendar_sync_adopts_imported_backrefs_and_skips_foreign_calendars() {
        let tmp = fixture();
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-new");
        write(
            &tmp.path().join("calendar/imported.md"),
            &format!("---\ntitle: 수업\ncalendarId: {CHU_AIO}\ncalendarEventId: evt-imp\ncalendarStart: \"2026-07-21T13:00:00+09:00\"\ncalendarEnd: \"2026-07-21T14:00:00+09:00\"\n---\n"),
        );
        write(
            &tmp.path().join("calendar/by-key.md"),
            "---\ntitle: 키로 표기\ncalendarId: chu_aio\ncalendarEventId: evt-key\ncalendarStart: 2026-07-21T15:00\n---\n",
        );
        write(
            &tmp.path().join("calendar/rise.md"),
            "---\ntitle: RISE\ncalendarId: c_rise@group.calendar.google.com\ncalendarEventId: evt-rise\ncalendarStart: 2026-07-21T16:00\n---\n",
        );
        write(
            &tmp.path().join("calendar/personal.md"),
            "---\ntitle: 개인\ncalendarId: primary\ncalendarStart: 2026-07-21T17:00\n---\n",
        );
        let outcome = run(&tmp, &gws, NOW);
        assert_eq!(outcome.adopted, 2);
        assert_eq!(outcome.skipped_foreign, 2);
        assert_eq!(outcome.inserts, 0);
        assert!(!log.exists(), "adoption must not call the provider");
        let ledger = load_ledger(tmp.path()).unwrap();
        assert_eq!(ledger.events.len(), 2);
        assert!(ledger.events.contains_key("evt-imp"));
        assert!(ledger.events.contains_key("evt-key"));

        // Editing an adopted note patches the adopted event id.
        let edited =
            note(&tmp, "calendar/imported.md").replace("T13:00:00+09:00", "T13:30:00+09:00");
        write(&tmp.path().join("calendar/imported.md"), &edited);
        let outcome = run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
        assert_eq!(outcome.patches, 1);
        assert!(fs::read_to_string(&log)
            .unwrap()
            .contains(r#""eventId":"evt-imp""#));
        // A task note and its receipt sharing one event id stay one event.
        write(&tmp.path().join("tasks/active/imported-task.md"), &edited);
        let outcome = run(&tmp, &gws, "2026-07-21T09:10:00+09:00");
        // imported.md, by-key.md and the receipt-sharing task note: all unchanged.
        assert_eq!(
            (outcome.patches, outcome.deletes, outcome.unchanged),
            (0, 0, 3)
        );
    }

    #[test]
    fn calendar_sync_auth_failure_blocks_and_retries_through_outbox() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let denied = tmp.path().join("gws-denied");
        crate::test_support::write_executable_fixture(
            &denied,
            "#!/bin/sh\necho 'Error: token expired, please login again' >&2\nexit 1\n",
            0o755,
        )
        .unwrap();
        let outcome = run(&tmp, &denied, NOW);
        assert_eq!(
            (outcome.inserts, outcome.blocked, outcome.drained),
            (1, 1, 0)
        );
        let work_path = tmp.path().to_string_lossy().to_string();
        let records = read_task_integrations(work_path.clone()).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, OutboxStatus::AuthBlocked);
        assert_eq!(records[0].op, OutboxOp::CalendarUpsert);
        assert!(!note(&tmp, "tasks/active/focus.md").contains("calendarEventId"));

        // A second run does not queue a duplicate while the record is blocked.
        let again = run(&tmp, &denied, "2026-07-21T09:05:00+09:00");
        assert_eq!((again.inserts, again.pending), (0, 1));
        assert_eq!(read_task_integrations(work_path.clone()).unwrap().len(), 1);

        // Re-auth: the existing outbox retry requeues and the next run drains it.
        task_integrations_retry(
            work_path.clone(),
            None,
            "2026-07-21T09:06:00+09:00".to_string(),
        )
        .unwrap();
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
        let drained = run(&tmp, &gws, "2026-07-21T09:07:00+09:00");
        assert_eq!(
            (drained.inserts, drained.pending, drained.drained),
            (0, 1, 1)
        );
        assert_eq!(count(&log, "events insert"), 1);
        assert!(note(&tmp, "tasks/active/focus.md").contains("calendarEventId: evt-1"));
        assert_eq!(
            read_task_integrations(work_path).unwrap()[0].status,
            OutboxStatus::Synced
        );
    }

    const REL: &str = "tasks/active/focus.md";

    /// A synced note whose next request fails with a 503 and stays queued.
    fn queued_after(edit: impl Fn(&str) -> String) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = fixture();
        write(&tmp.path().join(REL), FOCUS);
        let (first, _) = fake_gws(&tmp.path().join(".maru"), "gws-first", "evt-old");
        run(&tmp, &first, NOW);
        let edited = edit(&note(&tmp, REL));
        write(&tmp.path().join(REL), &edited);
        let down = crate::today_outbox::tests::gws_failure_script(503, "backend unavailable");
        let down = failing_gws(&tmp, "gws-down", down);
        assert_eq!(run(&tmp, &down, "2026-07-21T09:01:00+09:00").failed, 1);
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-new");
        (tmp, gws, log)
    }

    #[test]
    fn a_queued_delete_is_dropped_once_a_note_names_the_event_again() {
        let untimed = |raw: &str| {
            raw.lines()
                .filter(|line| !line.starts_with("calendarStart"))
                .map(|line| format!("{line}\n"))
                .collect::<String>()
        };
        for restored in [REL, "calendar/block.md"] {
            let (tmp, gws, log) = queued_after(untimed);
            let raw = FOCUS.replacen("---\n", "---\ncalendarEventId: evt-old\n", 1);
            write(&tmp.path().join(restored), &raw);
            run(&tmp, &gws, "2026-07-21T09:30:00+09:00");
            run(&tmp, &gws, "2026-07-21T09:40:00+09:00");
            assert_eq!(count(&log, "events delete"), 0, "{restored}");
            assert!(note(&tmp, restored).contains("calendarEventId: evt-old"));
        }
        // Still unwanted: the delete goes out.
        let (tmp, gws, log) = queued_after(untimed);
        run(&tmp, &gws, "2026-07-21T09:30:00+09:00");
        assert_eq!(count(&log, "events delete"), 1);
    }

    #[test]
    fn a_queued_update_is_sent_only_while_the_note_still_asks_for_it() {
        let later = |raw: &str| raw.replace("T11:00", "T11:30");
        let (_tmp, gws, log) = queued_after(later);
        run(&_tmp, &gws, "2026-07-21T09:30:00+09:00");
        assert_eq!(count(&log, "events patch"), 1);

        // Changed again: only the newest time is sent.
        let (tmp, gws, log) = queued_after(later);
        write(
            &tmp.path().join(REL),
            &note(&tmp, REL).replace("T11:30", "T11:45"),
        );
        run(&tmp, &gws, "2026-07-21T09:30:00+09:00");
        run(&tmp, &gws, "2026-07-21T09:40:00+09:00");
        assert_eq!((count(&log, "T11:30"), count(&log, "T11:45")), (0, 1));

        // Unlinked by the person: the old ID never comes back.
        let (tmp, gws, log) = queued_after(later);
        let unlinked = note(&tmp, REL).replace("calendarEventId: evt-old\n", "");
        write(&tmp.path().join(REL), &unlinked);
        run(&tmp, &gws, "2026-07-21T09:30:00+09:00");
        assert_eq!(note(&tmp, REL), unlinked);
        run(&tmp, &gws, "2026-07-21T09:40:00+09:00");
        assert_eq!(count(&log, "events patch"), 0);
        assert_eq!(count(&log, "events insert"), 1);
        assert!(note(&tmp, REL).contains("calendarEventId: evt-new"));

        // Cancelled or moved: the queued text is dropped, and nothing is added.
        let (tmp, gws, log) = queued_after(later);
        write(
            &tmp.path().join(REL),
            &note(&tmp, REL).replacen("---\n", "---\nstatus: cancelled\n", 1),
        );
        run(&tmp, &gws, "2026-07-21T09:30:00+09:00");
        assert_eq!(count(&log, "events patch"), 0);
        let (tmp, gws, log) = queued_after(later);
        fs::create_dir_all(tmp.path().join("tasks/waiting")).unwrap();
        fs::rename(
            tmp.path().join(REL),
            tmp.path().join("tasks/waiting/focus.md"),
        )
        .unwrap();
        run(&tmp, &gws, "2026-07-21T09:30:00+09:00");
        run(&tmp, &gws, "2026-07-21T09:40:00+09:00");
        assert_eq!(count(&log, "events insert"), 0);
        assert_eq!(count(&log, "events delete"), 0);
        assert_eq!(count(&log, "events patch"), 1);
    }

    #[test]
    fn hiding_a_note_with_maruignore_keeps_its_event() {
        let tmp = fixture();
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
        write(&tmp.path().join(REL), FOCUS);
        run(&tmp, &gws, NOW);
        write(&tmp.path().join(".maruignore"), &format!("{REL}\n"));
        let outcome = run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
        assert_eq!(outcome.deletes, 0);
        assert_eq!(count(&log, "events delete"), 0);
        // A hidden note that dropped its time wants no event any more.
        write(
            &tmp.path().join(REL),
            "---\ncalendarEventId: evt-1\n---\n",
        );
        run(&tmp, &gws, "2026-07-21T09:10:00+09:00");
        assert_eq!(count(&log, "events delete"), 1);
    }

    #[test]
    fn a_note_that_cannot_be_read_holds_the_delete_and_is_named() {
        let tmp = fixture();
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
        write(&tmp.path().join(REL), FOCUS);
        run(&tmp, &gws, NOW);
        let good = note(&tmp, REL);
        write(
            &tmp.path().join(REL),
            &good.replacen("---\n", "---\nbroken: [\n", 1),
        );
        run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
        assert_eq!(count(&log, "events delete"), 0);
        let held = records(&tmp)
            .into_iter()
            .find(|record| record.op == OutboxOp::CalendarDelete)
            .unwrap();
        assert_eq!(held.status, OutboxStatus::RetryNeeded);
        let error = held.last_error.unwrap();
        assert!(error.contains(REL), "{error}");

        write(&tmp.path().join(REL), &good);
        run(&tmp, &gws, "2026-07-21T09:30:00+09:00");
        assert_eq!(count(&log, "events delete"), 0);
        assert_eq!(note(&tmp, REL), good);
    }

    #[test]
    fn an_event_with_an_unknown_result_is_not_added_again_after_a_move() {
        let tmp = fixture();
        write(&tmp.path().join(REL), FOCUS);
        let lost = crate::today_outbox::tests::gws_failure_script(500, "connection reset")
            .replace("synthetic", "internalError")
            .replace("exit 1", "exit 5");
        let lost = failing_gws(&tmp, "gws-lost", lost);
        run(&tmp, &lost, NOW);
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-new");
        for moved in ["tasks/archive/focus.md", "tasks/archive/focus-2.md"] {
            fs::create_dir_all(tmp.path().join("tasks/archive")).unwrap();
            let from = if moved.ends_with("-2.md") {
                "tasks/archive/focus.md"
            } else {
                REL
            };
            fs::rename(tmp.path().join(from), tmp.path().join(moved)).unwrap();
            let outcome = run(&tmp, &gws, "2026-07-21T09:30:00+09:00");
            assert_eq!((outcome.inserts, outcome.pending), (0, 1), "{moved}");
        }
        assert!(!log.exists());
    }

    #[test]
    fn calendar_sync_crash_between_insert_and_write_back_repairs_without_duplicate() {
        let tmp = fixture();
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        run(&tmp, &gws, NOW);

        // Reproduce the crash window: the insert landed and the id is on the
        // record, but neither the note nor the ledger heard about it.
        let work_path = tmp.path().to_string_lossy().to_string();
        let mut record = read_task_integrations(work_path.clone()).unwrap().remove(0);
        assert_eq!(record.google_task_id, "evt-1");
        record.status = OutboxStatus::RetryNeeded;
        record.next_retry_at = None;
        record.link_pending = Some(true);
        crate::today_outbox::write_record(tmp.path(), &record).unwrap();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        fs::remove_file(ledger_path(tmp.path())).unwrap();

        let outcome = run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
        // The note looks new, but its in-flight record wins: no second insert.
        assert_eq!(
            (outcome.inserts, outcome.pending, outcome.drained),
            (0, 1, 1)
        );
        assert_eq!(count(&log, "events insert"), 1);
        assert_eq!(count(&log, "events patch"), 1);
        assert!(note(&tmp, "tasks/active/focus.md").contains("calendarEventId: evt-1"));
        assert!(load_ledger(tmp.path())
            .unwrap()
            .events
            .contains_key("evt-1"));
        let after = run(&tmp, &gws, "2026-07-21T09:10:00+09:00");
        assert_eq!((after.inserts, after.patches, after.unchanged), (0, 0, 1));
    }

    #[test]
    fn calendar_sync_dry_run_plans_without_writing() {
        let tmp = fixture();
        let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let outcome = calendar_sync_run(
            tmp.path().to_string_lossy().to_string(),
            None,
            Some(gws.to_string_lossy().to_string()),
            NOW.to_string(),
            true,
        )
        .unwrap();
        assert!(outcome.dry_run);
        assert_eq!(outcome.inserts, 1);
        assert_eq!(outcome.changes[0].action, "insert");
        assert!(!log.exists());
        assert!(!ledger_path(tmp.path()).exists());
        assert!(
            read_task_integrations(tmp.path().to_string_lossy().to_string())
                .unwrap()
                .is_empty()
        );
        assert_eq!(note(&tmp, "tasks/active/focus.md"), FOCUS);
    }

    #[test]
    fn calendar_sync_cli_and_ipc_share_the_entry_point() {
        // Same fixture twice: once through the CLI the daily job runs, once
        // through the function the IPC command wraps. Identical effects.
        let cli = fixture();
        let (gws_cli, log_cli) = fake_gws(cli.path(), "gws-ok", "evt-1");
        write(&cli.path().join("tasks/active/focus.md"), FOCUS);
        let code = crate::run_cli(vec![
            "calendar-sync".to_string(),
            "--work".to_string(),
            cli.path().to_string_lossy().to_string(),
            "--gws".to_string(),
            gws_cli.to_string_lossy().to_string(),
            "--json".to_string(),
        ]);
        assert_eq!(code, 0);

        let ipc = fixture();
        let (gws_ipc, log_ipc) = fake_gws(ipc.path(), "gws-ok", "evt-1");
        write(&ipc.path().join("tasks/active/focus.md"), FOCUS);
        let outcome = tauri::async_runtime::block_on(super::ipc::calendar_sync_run(
            ipc.path().to_string_lossy().to_string(),
            None,
            Some(gws_ipc.to_string_lossy().to_string()),
            NOW.to_string(),
            false,
        ))
        .unwrap();
        assert_eq!((outcome.inserts, outcome.drained), (1, 1));

        assert_eq!(count(&log_cli, "events insert"), 1);
        assert_eq!(count(&log_ipc, "events insert"), 1);
        assert_eq!(
            note(&cli, "tasks/active/focus.md"),
            note(&ipc, "tasks/active/focus.md")
        );
        let strip = |ledger: Ledger| {
            ledger
                .events
                .into_iter()
                .map(|(id, entry)| (id, entry.rel_path, entry.calendar_id, entry.payload))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            strip(load_ledger(cli.path()).unwrap()),
            strip(load_ledger(ipc.path()).unwrap())
        );
        // Usage errors and an unresolved workspace are CLI errors, not panics.
        assert_eq!(run_calendar_sync(&["--bogus".to_string()]), 2);
        assert_eq!(run_calendar_sync(&["--work".to_string()]), 2);
    }
}
