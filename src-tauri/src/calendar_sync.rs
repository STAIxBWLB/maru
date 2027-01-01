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
// Existence check: none is needed. When a patch gets 404/410, the outbox holds
// the request and leaves the note as it is: the event may be in another calendar.
// A person who wants a new event takes the ID out of the note, and a later sync
// plans the insert. The sync stays inside the declared `calendar.write` capability.
//
// Adoption: a note that already carries `calendarEventId` (imported by the
// task-management skill) but is unknown to the ledger is adopted without a
// provider call, trusting the backref. Notes whose `calendarId` names another
// calendar are never touched.

use crate::atask_lock::AtaskWorkspaceLock;
use crate::atomic_file::{write_atomic, PathTransactionLease, PathTransactionParent};
use crate::frontmatter::{update_frontmatter_content, FrontmatterValue};
use crate::inbox_settings::workspace_config_path;
use crate::today::parse_timezone;
use crate::today_calendar::{
    parse_event_time, string_field, CalendarPublishReservation, COMMITMENT_ROOTS,
};
use crate::today_outbox::{
    drain_reporting, enqueue_record_locked, link_conflict, list_all_records, list_records,
    outbox_dir_for, CalendarPayload, DrainOutcome, InsertGuard, OutboxListing, OutboxOp,
    OutboxRecord, OutboxRecordDraft, OutboxStatus, SentCounts, UnfinishedState,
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
        let listed = self.calendars.get(&key_or_id);
        if let Some((key, id)) = self.read_only.iter().find(|(key, id)| match listed {
            Some(listed) => *id == listed,
            None => **key == key_or_id || **id == key_or_id,
        }) {
            return Err(format!(
                "calendar_destination_read_only: {key} ({id}) is not a write destination"
            ));
        }
        if let Some(id) = listed {
            return Ok(id.clone());
        }
        if requested.is_none() {
            return Err(format!(
                "calendar_destination_unresolved: default_calendar '{key_or_id}' has no task_management.google.calendar.calendars entry"
            ));
        }
        Ok(key_or_id)
    }

    /// The time zone of a note without `timezone`.
    fn default_tz(&self) -> Result<Tz, String> {
        let tz = self.timezone.as_deref().map(parse_timezone).transpose()?;
        Ok(tz.unwrap_or(chrono_tz::UTC))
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

const EVENT_KEYS: [&str; 2] = ["calendarEventId", "calendar_event_id"];
const CALENDAR_KEYS: [&str; 2] = ["calendarId", "calendar_id"];

/// The event or calendar that a note names, read as the check before a call reads it.
fn link_value(frontmatter: &JsonValue, keys: [&str; 2]) -> Option<String> {
    keys.iter()
        .find_map(|key| crate::tasks::string_field(frontmatter, key))
}

/// After a successful insert/patch: put `calendarEventId`/`calendarId` on the
/// note. The caller found the note by the ID or by the line of the insert in
/// `raw`, so only what is missing is filled.
pub(crate) fn write_back_event_id(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    record: &OutboxRecord,
    raw: &str,
) -> Result<(), String> {
    let frontmatter = note_frontmatter(raw);
    let missing = |keys| link_value(&frontmatter, keys).is_none();
    let mut updated = crate::today_outbox::without_request(raw, record)?;
    let new_id = missing(EVENT_KEYS);
    if new_id {
        updated = update_frontmatter_content(
            &updated,
            "calendarEventId",
            Some(FrontmatterValue::String(record.google_task_id.clone())),
        )?;
    }
    // A new ID comes with the calendar that has the event, whatever the note names
    // now and in whichever spelling.
    let calendar = record.calendar_id.clone();
    let unnamed = missing(CALENDAR_KEYS);
    if new_id || (unnamed && calendar.is_some()) {
        updated = update_frontmatter_content(&updated, "calendar_id", None)?;
        updated = update_frontmatter_content(
            &updated,
            "calendarId",
            calendar.map(FrontmatterValue::String),
        )?;
    }
    if updated == raw {
        return Ok(());
    }
    crate::today_outbox::replace_note(
        workspace,
        lease,
        work,
        record.op,
        &record.task_path,
        raw,
        &updated,
    )
}

/// A write conflict tells the person to refresh Tasks, which does not help with
/// a calendar note.
pub(crate) fn name_note(err: String, rel_path: &str) -> String {
    err.replace(
        "Refresh Tasks and make a new edit",
        &format!("Check {rel_path}, then run the calendar sync again"),
    )
}

/// Record in the ledger what Google has now. Task requests have no event.
pub(crate) fn remember_event(work: &Path, record: &OutboxRecord) -> Result<(), String> {
    let Some(payload) = &record.calendar else {
        return Ok(());
    };
    let mut ledger = load_ledger(work)?;
    ledger.events.insert(
        record.google_task_id.clone(),
        LedgerEntry {
            rel_path: record.task_path.clone(),
            calendar_id: record.calendar_id.clone().unwrap_or_default(),
            payload: payload.clone(),
            synced_at: record.updated_at.clone(),
        },
    );
    save_ledger(work, &ledger)
}

/// After a successful (or already-gone) delete: clear the backref of a note that
/// still points at this event.
pub(crate) fn forget_event(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work: &Path,
    rel_path: &str,
    raw: &str,
) -> Result<(), String> {
    let mut updated = raw.to_string();
    for key in [
        "calendarEventId",
        "calendar_event_id",
        "calendarId",
        "calendar_id",
    ] {
        updated = update_frontmatter_content(&updated, key, None)
            .map_err(|err| format!("{err} ({rel_path})"))?;
    }
    let op = crate::today_outbox::OutboxOp::CalendarDelete;
    crate::today_outbox::replace_note(workspace, lease, work, op, rel_path, raw, &updated)
}

pub(crate) fn forget_ledger_event(work: &Path, event_id: &str) -> Result<(), String> {
    let mut ledger = load_ledger(work)?;
    if ledger.events.remove(event_id).is_some() {
        save_ledger(work, &ledger)?;
    }
    Ok(())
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
    /// Notes whose link is unclear: path → reason and every event ID in the note.
    unclear: BTreeMap<String, (String, Vec<String>)>,
}

/// The event a note asks for, `None` without a parseable `calendarStart`.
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
    let cancelled = string_field(frontmatter, &["status"])
        .is_some_and(|status| status.eq_ignore_ascii_case("cancelled"));
    Some(TimedNote {
        rel_path: rel_path.to_string(),
        calendar_id: link_value(frontmatter, CALENDAR_KEYS),
        event_id: link_value(frontmatter, EVENT_KEYS),
        cancelled,
        payload: CalendarPayload {
            summary,
            start_iso: start.to_rfc3339(),
            end_iso: end.to_rfc3339(),
            time_zone: note_tz.name().to_string(),
        },
    })
}

/// The calendar that a key or an ID names in the settings of now. None when Maru
/// may not write into it.
pub(crate) fn calendar_named(work: &Path, key_or_id: &str) -> Result<Option<String>, String> {
    Ok(CalendarDestinations::load(work)?
        .resolve(Some(key_or_id))
        .ok())
}

/// Whether the settings forbid Maru to write into the calendar with this ID.
pub(crate) fn calendar_read_only(work: &Path, id: &str) -> Result<bool, String> {
    let settings = CalendarDestinations::load(work)?;
    Ok(settings.read_only.values().any(|listed| listed == id))
}

/// The settings that decide whether a note gives an event, for the check right
/// before a queued request is sent (#790).
pub(crate) struct EventRules {
    destinations: CalendarDestinations,
    default_tz: Tz,
    ignored: Vec<String>,
}

impl EventRules {
    pub(crate) fn load(work: &Path) -> Result<Self, String> {
        let destinations = CalendarDestinations::load(work)?;
        Ok(Self {
            default_tz: destinations.default_tz()?,
            destinations,
            ignored: load_maruignore(work),
        })
    }

    /// The event this note asks for now and its calendar, by the rules of the
    /// scan. `queued` is the calendar of the request, for a note without one.
    pub(crate) fn event(
        &self,
        rel_path: &str,
        header: &JsonValue,
        queued: Option<&str>,
    ) -> Option<(CalendarPayload, Option<String>)> {
        if matches_maruignore(Path::new(rel_path), &self.ignored) {
            return None;
        }
        let note = timed_note(rel_path, header, self.default_tz).filter(|note| !note.cancelled)?;
        let named = note.calendar_id.as_deref().filter(|id| queued != Some(*id));
        let Some(named) = named else {
            // The calendar of a request is an ID already, also where the note has
            // it. A key of the settings may have the same text by now.
            let closed =
                |id: &str| (self.destinations.read_only.values()).any(|listed| listed == id);
            let open = !queued.is_some_and(closed);
            return open.then(|| (note.payload, queued.map(str::to_string)));
        };
        let calendar = self.destinations.resolve(Some(named)).ok()?;
        // A run may name a calendar that the settings do not list.
        let allowed = queued == Some(calendar.as_str())
            || self
                .destinations
                .calendars
                .values()
                .any(|id| *id == calendar);
        allowed.then_some((note.payload, Some(calendar)))
    }
}

fn scan_notes(work: &Path, default_tz: Tz) -> Result<Scan, String> {
    let ignore_patterns = load_maruignore(work);
    let mut scan = Scan::default();
    // One root may be a link into the other. A note then counts once, by its first name.
    let mut seen = HashSet::new();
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
            if !seen.insert(path.canonicalize().unwrap_or_else(|_| path.clone())) {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            let frontmatter = note_frontmatter(&raw);
            if let Some(reason) = link_conflict(OutboxOp::CalendarUpsert, &rel_path, &frontmatter) {
                let ids = EVENT_KEYS.iter();
                let ids = ids.filter_map(|key| crate::tasks::string_field(&frontmatter, key));
                scan.unclear
                    .insert(rel_path.clone(), (reason, ids.collect()));
            }
            let event_id = link_value(&frontmatter, EVENT_KEYS);
            if let Some(id) = &event_id {
                scan.backrefs
                    .entry(id.clone())
                    .or_default()
                    .push(rel_path.clone());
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
    /// | `refused`, or `held` | `failed` | `not sent` for a calendar request of
    /// this run that is not done. `held` can also mean that Google confirmed it
    /// and Maru could not store that; the reason then says so
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    /// Why the note waits or was refused, with the next step or Google's answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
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
    /// Notes that still wait for an earlier request after the run (a dry run:
    /// before it); not re-planned.
    pub pending: usize,
    /// Outbox totals of this run, which sends calendar requests only (#782).
    pub drained: usize,
    pub failed: usize,
    pub blocked: usize,
    /// At least one request blocked in this run failed on sign-in.
    #[serde(default)]
    pub sign_in_required: bool,
    /// Events of this run whose result nobody knows, included in `blocked`.
    #[serde(default)]
    pub unconfirmed: usize,
    /// What Google confirmed, where the counts above say what was planned.
    #[serde(default)]
    pub sent: SentCounts,
    pub changes: Vec<CalendarSyncChange>,
}

impl CalendarSyncOutcome {
    /// Requests of this run that failed or are held.
    fn problems(&self) -> usize {
        self.failed + self.blocked
    }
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

/// Why this note waits for an earlier request. The text is empty when that
/// request is only due or still being sent. A request for its event is found by
/// the ID, because the note may have moved since.
fn waits(
    records: &[OutboxRecord],
    guard: &InsertGuard,
    rel_path: &str,
    event_id: Option<&str>,
    destination: &str,
) -> Option<String> {
    let own = records.iter().find(|record| {
        record.op.is_calendar()
            && record.status != OutboxStatus::Synced
            && (event_id.is_some_and(|id| {
                // A person wrote the ID into the note of an open insert, which may
                // have moved: its calendar is the one of that request.
                id == record.google_task_id || guard.carried_by(record, rel_path)
            }) || guard.is_at(record, rel_path))
    });
    match own {
        // Stored before the call, for the case that no answer comes.
        Some(record) if record.status == OutboxStatus::Syncing => Some(String::new()),
        Some(record) => Some(record.last_error.clone().unwrap_or_default()),
        None => match event_id {
            Some(id) => guard.event_elsewhere(rel_path, id, destination),
            None => guard.blocker(OutboxOp::CalendarUpsert, rel_path, None),
        },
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
    match sync_reporting(work_path, destination, gws_path, now_iso, dry_run)? {
        (_, Some(error)) => Err(error),
        (outcome, None) => Ok(outcome),
    }
}

/// The same run, with the outcome also when an error stopped the sending or the
/// list could not be read after it. The error names the requests that ended.
fn sync_reporting(
    work_path: String,
    destination: Option<String>,
    gws_path: Option<String>,
    now_iso: String,
    dry_run: bool,
) -> Result<(CalendarSyncOutcome, Option<String>), String> {
    let work = normalize_existing_dir(&work_path)?;
    DateTime::parse_from_rfc3339(&now_iso)
        .map_err(|err| format!("now_iso must be RFC3339: {err}"))?;
    let _reservation = CalendarPublishReservation::acquire(&work)?;
    let destinations = CalendarDestinations::load(&work)?;
    let destination = destinations.resolve(destination.as_deref())?;
    let tz = destinations.default_tz()?;
    let workspace = (!dry_run)
        .then(|| AtaskWorkspaceLock::acquire(&work))
        .transpose()?;
    let scan = scan_notes(&work, tz)?;
    let mut ledger = load_ledger(&work)?;
    let records = list_records(&work)?;
    let in_flight: Vec<&OutboxRecord> = records
        .iter()
        .filter(|record| record.op.is_calendar() && record.status != OutboxStatus::Synced)
        .collect();
    let guard = InsertGuard::new(&work, &records);
    let mut pending_events: HashSet<&str> = in_flight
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
    let mut change = |rel_path: &str, action: &str, event_id: Option<&str>, reason| {
        outcome.changes.push(CalendarSyncChange {
            rel_path: rel_path.to_string(),
            action: action.to_string(),
            event_id: event_id.map(ToString::to_string),
            reason,
        });
    };

    for note in &scan.timed {
        outcome.scanned += 1;
        if let Some((reason, _)) = scan.unclear.get(&note.rel_path) {
            // Taking one of the two could change or delete an event of another item.
            outcome.pending += 1;
            change(&note.rel_path, "pending", None, Some(reason.clone()));
            continue;
        }
        if let Some(calendar) = &note.calendar_id {
            if !destinations.is_destination(calendar, &destination) {
                outcome.skipped_foreign += 1;
                change(
                    &note.rel_path,
                    "skipForeign",
                    note.event_id.as_deref(),
                    None,
                );
                continue;
            }
        }
        if note.cancelled {
            // Not live: the sweep below deletes its event if the ledger knows it.
            continue;
        }
        let event_id = note.event_id.as_deref();
        if let Some(reason) = waits(&records, &guard, &note.rel_path, event_id, &destination) {
            outcome.pending += 1;
            let reason = Some(reason).filter(|reason| !reason.is_empty());
            // The sweep must not take its event for one that no note has.
            pending_events.extend(note.event_id.as_deref());
            change(&note.rel_path, "pending", note.event_id.as_deref(), reason);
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
                        change(&note.rel_path, "patch", Some(id), None);
                        drafts.push(upsert_draft(note, &destination, Some(id)));
                    }
                    None => {
                        outcome.adopted += 1;
                        change(&note.rel_path, "adopt", Some(id), None);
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
                change(&note.rel_path, "insert", None, None);
                drafts.push(upsert_draft(note, &destination, None));
            }
        }
    }

    // A note without a time is not in the loop above.
    for (rel_path, (reason, _)) in &scan.unclear {
        let timed = scan.timed.iter().any(|note| note.rel_path == *rel_path);
        if !timed {
            outcome.pending += 1;
            change(rel_path, "pending", None, Some(reason.clone()));
        }
    }

    // Sweep: a ledger event no live timed note claims any more (times removed,
    // note cancelled or deleted) is deleted remotely and its backref cleared.
    for (event_id, entry) in &ledger.events {
        if live_events.contains(event_id) || pending_events.contains(event_id.as_str()) {
            continue;
        }
        if (scan.unclear.values()).any(|(_, ids)| ids.contains(event_id)) {
            // A person first says which of its events the note is about.
            continue;
        }
        let rel_path = scan
            .backrefs
            .get(event_id)
            .and_then(|paths| paths.first())
            .cloned()
            .unwrap_or_else(|| entry.rel_path.clone());
        outcome.deletes += 1;
        change(&rel_path, "delete", Some(event_id), None);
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
        return Ok((outcome, None));
    };
    if ledger_dirty {
        save_ledger(&work, &ledger)?;
    }
    for draft in drafts {
        enqueue_record_locked(&workspace, &work, draft, &now_iso)?;
    }
    drop(workspace);
    let folder = PathTransactionParent::capture(&outbox_dir_for(&work));
    let run = drain_reporting(work_path, now_iso, gws_path, None, |op| op.is_calendar());
    let (mut drain, mut error) = match run {
        Ok(mut drain) => {
            let error = drain.error.take().map(|error| drain.named_in(error));
            (drain, error)
        }
        Err(error) => (DrainOutcome::default(), Some(error)),
    };
    outcome.drained = drain.drained;
    outcome.failed = drain.failed;
    outcome.blocked = drain.blocked;
    outcome.sign_in_required = drain.sign_in_required;
    outcome.unconfirmed = drain.unconfirmed;
    outcome.sent = std::mem::take(&mut drain.sent);
    // The drain may have ended what a note was waiting for. A request that cannot
    // be read now still waits, unless this run ended it.
    let (mut listing, complete) = match list_all_records(&work) {
        Ok(listing) => {
            // A folder that is gone or was replaced lists as an empty one.
            let complete = listing.unreadable.is_empty()
                && folder.is_ok_and(|folder| folder.revalidate().is_ok());
            (listing, complete)
        }
        Err(unread) => {
            error.get_or_insert_with(|| drain.named_in(unread));
            (OutboxListing::default(), false)
        }
    };
    // An older copy of the folder can still have a request that this run ended.
    (listing.records).retain(|r| r.status == OutboxStatus::Synced || !drain.ended.contains(&r.id));
    if !complete {
        let mut read: HashSet<String> = listing.records.iter().map(|r| r.id.clone()).collect();
        // The recovery at the start of the run may have changed what was read before it.
        let known = std::mem::take(&mut drain.read);
        listing.records.extend(
            (known.into_iter().chain(records))
                .filter(|r| !drain.ended.contains(&r.id) && read.insert(r.id.clone())),
        );
        for record in &mut listing.records {
            // What this run learned replaces the reason from before it.
            let tried = drain.unfinished.iter().find(|request| {
                request.id == record.id && request.state != UnfinishedState::NotSent
            });
            if let Some(request) = tried {
                record.last_error = Some(request.reason.clone());
            }
        }
    }
    let guard = InsertGuard::new(&work, &listing.records);
    outcome.changes.retain_mut(|change| {
        if change.action != "pending" {
            return true;
        }
        let raw = fs::read_to_string(work.join(&change.rel_path)).unwrap_or_default();
        let header = note_frontmatter(&raw);
        let event_id = link_value(&header, EVENT_KEYS);
        let reason =
            link_conflict(OutboxOp::CalendarUpsert, &change.rel_path, &header).or_else(|| {
                let event_id = event_id.as_deref();
                waits(
                    &listing.records,
                    &guard,
                    &change.rel_path,
                    event_id,
                    &destination,
                )
            });
        change.reason = reason.clone().filter(|reason| !reason.is_empty());
        reason.is_some()
    });
    outcome.pending = outcome
        .changes
        .iter()
        .filter(|change| change.action == "pending")
        .count();
    outcome
        .changes
        .extend(drain.refused.into_iter().map(|refused| CalendarSyncChange {
            rel_path: refused.rel_path,
            action: "refused".into(),
            event_id: None,
            reason: Some(refused.reason),
        }));
    for request in drain.unfinished {
        let reason = Some(request.reason).filter(|reason| !reason.is_empty());
        // The note that waits for this request already shows the reason.
        let shown = outcome.changes.iter().any(|change| {
            change.action == "pending"
                && change.rel_path == request.rel_path
                && change.reason == reason
        });
        if !shown {
            outcome.changes.push(CalendarSyncChange {
                rel_path: request.rel_path,
                action: request.state.label().into(),
                event_id: None,
                reason,
            });
        }
    }
    Ok((outcome, error))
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
        for change in &outcome.changes {
            // Attention lists the reason of a stored record.
            let listed = problems.iter().any(|problem| {
                problem.task_path == change.rel_path
                    && Some(&problem.error) == change.reason.as_ref()
            });
            if let Some(reason) = change.reason.as_ref().filter(|_| !listed) {
                text.push('\n');
                text.push_str(&style.bullet(
                    if matches!(change.action.as_str(), "refused" | "failed") {
                        Marker::Fail
                    } else {
                        Marker::Warn
                    },
                    &format!(
                        "{} {}: {}",
                        change.action,
                        crate::cli_output::sanitize_terminal_text(&change.rel_path),
                        crate::cli_output::sanitize_terminal_text(reason)
                    ),
                ));
            }
        }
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
    // A refused insert leaves no record, and a web change that waits for its
    // receipt stays unchanged; their reasons are under Changes.
    let explained = outcome
        .changes
        .iter()
        .filter(|change| matches!(change.action.as_str(), "refused" | "held" | "failed"))
        .count();
    if outcome.problems() > explained || !problems.is_empty() {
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
    }
    text.push_str("\n\n");
    text.push_str(&style.summary(outcome.failed, outcome.blocked, outcome.drained));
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

/// The calendar records left failed or blocked, read-only, for the report.
fn problem_records(work: &Path) -> Vec<ProblemRecord> {
    let Ok(records) = crate::today_outbox::list_records(work) else {
        return Vec::new();
    };
    records
        .into_iter()
        .filter(|record| record.op.is_calendar())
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

/// `maru calendar-sync`: the daily job's entry point. Exit 1 when a request of
/// this run failed or was held or an error stopped the run, 0 otherwise, 2 on
/// usage errors. A request held since an earlier run does not count.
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
    match sync_reporting(work, destination, gws, now_iso, dry_run) {
        Ok((outcome, error)) => {
            if let Some(text) = run_output(&outcome, error.is_some(), json, &work_for_report) {
                println!("{text}");
            }
            match error {
                Some(error) => crate::cli_output::fail(&format!("calendar-sync: {error}")),
                None => i32::from(outcome.problems() > 0),
            }
        }
        Err(err) => crate::cli_output::fail(&format!("calendar-sync: {err}")),
    }
}

/// What a run prints on standard output. The text form of a run that an error
/// stopped is that error, which names the requests on standard error.
fn run_output(
    outcome: &CalendarSyncOutcome,
    stopped: bool,
    json: bool,
    work: &Path,
) -> Option<String> {
    if json {
        return Some(serde_json::to_string_pretty(outcome).unwrap_or_default());
    }
    if stopped {
        return None;
    }
    let problems = if outcome.problems() > 0 {
        problem_records(work)
    } else {
        Vec::new()
    };
    let style = crate::cli_output::stdout_style();
    Some(render_calendar_sync(&style, outcome, &problems, work))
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
    use crate::today_outbox::{stored_requests, task_integrations_retry};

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
                "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/{name}.log\"\necho '{{\"id\":\"{event_id}\"}}'\nexit 0\n"
            ),
            0o755,
        )
        .unwrap();
        (bin, log)
    }

    fn run(tmp: &tempfile::TempDir, gws: &Path, now: &str) -> CalendarSyncOutcome {
        calendar_sync_run(
            tmp.path().to_string_lossy().to_string(),
            None,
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

    fn queue_task_insert(tmp: &tempfile::TempDir) {
        write(
            &tmp.path().join("tasks/active/todo.md"),
            "---\nstatus: active\n---\n# To do\n",
        );
        let draft = OutboxRecordDraft {
            op: OutboxOp::Upsert,
            task_path: "tasks/active/todo.md".into(),
            google_task_id: String::new(),
            google_task_list_id: Some("list-7".into()),
            payload: Some(crate::today_outbox::UpsertPayload {
                title: "To do".into(),
                notes: String::new(),
                due: None,
            }),
            status: OutboxStatus::Ready,
            web_action_id: None,
            calendar_id: None,
            calendar: None,
        };
        crate::today_outbox::enqueue_record(tmp.path(), draft, NOW).unwrap();
    }

    /// The files of the task requests in the outbox, by name.
    fn task_files(tmp: &tempfile::TempDir) -> BTreeMap<String, Vec<u8>> {
        let rows = stored_requests(tmp.path().to_string_lossy().into_owned()).unwrap();
        rows.iter()
            .filter(|row| !row.op.is_calendar())
            .map(|row| {
                let name = format!(".maru/today/outbox/{}.json", row.id);
                let bytes = fs::read(tmp.path().join(&name)).unwrap();
                (name, bytes)
            })
            .collect()
    }

    /// Send only this request, as the person does in Sync status.
    fn send_chosen(tmp: &tempfile::TempDir, gws: &Path, id: &str) -> DrainOutcome {
        drain_reporting(
            tmp.path().to_string_lossy().into_owned(),
            NOW.into(),
            Some(gws.to_string_lossy().into_owned()),
            Some(&[id.to_string()]),
            |_| true,
        )
        .unwrap()
    }

    #[test]
    fn a_sync_leaves_every_task_request_as_it_is_until_the_person_sends_it() {
        // (state, time of the next try): a first try, a later one that is due, a held one.
        for (status, retry_at) in [
            (OutboxStatus::Ready, None),
            (OutboxStatus::RetryNeeded, Some("2026-07-20T09:00:00+09:00")),
            (OutboxStatus::AuthBlocked, None),
        ] {
            let tmp = fixture();
            queue_task_insert(&tmp);
            write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
            let mut task = list_records(tmp.path()).unwrap().remove(0);
            task.status = status;
            task.next_retry_at = retry_at.map(String::from);
            task.last_error = retry_at.map(|_| "slow down".into());
            let file = format!(".maru/today/outbox/{}.json", task.id);
            write(
                &tmp.path().join(file),
                &serde_json::to_string(&task).unwrap(),
            );
            let before = task_files(&tmp);
            let todo = note(&tmp, "tasks/active/todo.md");
            let (gws, log) = fake_gws(tmp.path(), "gws", "new-1");

            let outcome = run(&tmp, &gws, NOW);
            assert_eq!(count(&log, "events insert"), 1, "{status:?}");
            assert_eq!(count(&log, "tasks "), 0, "{status:?}");
            assert_eq!(
                (outcome.drained, outcome.failed, outcome.blocked),
                (1, 0, 0),
                "{status:?}"
            );
            assert_eq!(before.len(), 1);
            assert_eq!(task_files(&tmp), before, "{status:?}");
            assert_eq!(note(&tmp, "tasks/active/todo.md"), todo, "{status:?}");
            // The report is about the calendar, so it names no task request.
            assert!(outcome
                .changes
                .iter()
                .all(|change| change.rel_path != "tasks/active/todo.md"));
            assert_eq!(problem_records(tmp.path()), Vec::new(), "{status:?}");

            // It still waits in Sync status, and the choice there sends it.
            let open = open_requests(&tmp);
            assert_eq!(open.len(), 1, "{status:?}");
            assert_eq!((&open[0].id, open[0].status), (&task.id, status));
            assert_eq!(send_chosen(&tmp, &gws, &task.id).drained, 1, "{status:?}");
            assert_eq!(count(&log, "tasks insert"), 1, "{status:?}");
            assert!(open_requests(&tmp).is_empty(), "{status:?}");
        }
    }

    #[test]
    fn a_task_request_alone_does_not_make_a_sync_need_gws() {
        let tmp = fixture();
        queue_task_insert(&tmp);
        let before = task_files(&tmp);
        let missing = tmp.path().join("no-gws").to_string_lossy().into_owned();
        let work = tmp.path().to_string_lossy().into_owned();
        let (outcome, error) =
            sync_reporting(work, None, Some(missing), NOW.into(), false).unwrap();
        assert_eq!((error, outcome.problems()), (None, 0));
        assert_eq!(task_files(&tmp), before);
    }

    #[test]
    fn the_run_sends_its_own_events_and_no_task_request() {
        for (event, lost) in [(false, true), (true, true), (false, false), (true, false)] {
            let tmp = fixture();
            queue_task_insert(&tmp);
            if event {
                write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
            }
            let (mut gws, mut log) = fake_gws(tmp.path(), "gws", "new-1");
            if lost {
                log = tmp.path().join("lost.log");
                gws = tmp.path().join("gws-lost");
                let script = format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 1\n", log.display());
                crate::test_support::write_executable_fixture(&gws, script, 0o755).unwrap();
            }
            let outcome = run(&tmp, &gws, NOW);
            let label = format!("event {event}, lost {lost}");
            assert_eq!(count(&log, "tasks "), 0, "{label}");
            assert_eq!(count(&log, "events insert"), usize::from(event), "{label}");
            let (held, made) = (usize::from(event && lost), usize::from(event && !lost));
            assert_eq!(
                (outcome.blocked, outcome.unconfirmed, outcome.failed),
                (held, held, 0),
                "{label}"
            );
            assert_eq!(
                (outcome.drained, outcome.sent.inserts),
                (made, made),
                "{label}"
            );
            if event {
                let text = note(&tmp, "tasks/active/focus.md");
                assert_eq!(text.contains("calendarEventInsert: "), lost, "{label}");
                assert_eq!(text.contains("calendarEventId: new-1"), !lost, "{label}");
            }
        }
    }

    #[test]
    fn a_moved_note_waiting_for_an_unknown_insert_counts_as_pending() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus-2.md"), FOCUS);
        let lost = tmp.path().join("gws-lost");
        crate::test_support::write_executable_fixture(&lost, "#!/bin/sh\nexit 1\n", 0o755).unwrap();
        assert_eq!(run(&tmp, &lost, NOW).unconfirmed, 1);

        fs::create_dir_all(tmp.path().join("tasks/done")).unwrap();
        fs::rename(
            tmp.path().join("tasks/active/focus-2.md"),
            tmp.path().join("tasks/done/focus-2-2.md"),
        )
        .unwrap();
        let (gws, log) = fake_gws(tmp.path(), "gws", "evt-2");
        let outcome = run(&tmp, &gws, "2026-07-21T12:00:00+09:00");
        assert_eq!((outcome.pending, outcome.inserts), (1, 0));
        assert_eq!(count(&log, "events insert"), 0);
        assert_eq!(
            stored_requests(tmp.path().to_string_lossy().into())
                .unwrap()
                .len(),
            1
        );
    }

    /// The line of the refused request is in the moved note, so the scan queues no
    /// second request for it.
    #[test]
    fn a_refused_event_of_a_note_that_moved_during_the_call_is_made_once() {
        for retried in [false, true] {
            let tmp = fixture();
            let (first, moved) = ("tasks/active/focus.md", "tasks/scheduled/focus.md");
            write(&tmp.path().join(first), FOCUS);
            fs::create_dir_all(tmp.path().join("tasks/scheduled")).unwrap();
            let refuses = tmp.path().join("gws-refuses");
            let script = format!(
                "#!/bin/sh\n(cd '{}' && mv {first} {moved})\n{}",
                tmp.path().display(),
                crate::today_outbox::tests::gws_failure_script(429, "Quota")
                    .trim_start_matches("#!/bin/sh\n"),
            );
            crate::test_support::write_executable_fixture(&refuses, script, 0o755).unwrap();
            run(&tmp, &refuses, NOW);
            let work = tmp.path().to_string_lossy().to_string();
            let rows = stored_requests(work.clone()).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].sent_from.as_deref(), Some(first), "{rows:?}");
            assert!(note(&tmp, moved).contains("calendarEventInsert"));

            let (gws, log) = fake_gws(tmp.path(), "gws", "evt-2");
            let retry = |now: &str| {
                crate::today_outbox::task_integrations_retry(work.clone(), None, now.into())
                    .unwrap();
            };
            if retried {
                retry("2026-07-21T12:00:00+09:00");
            }
            run(&tmp, &gws, "2026-07-21T12:00:00+09:00");
            retry("2026-07-21T13:00:00+09:00");
            run(&tmp, &gws, "2026-07-21T13:00:00+09:00");
            run(&tmp, &gws, "2026-07-21T14:00:00+09:00");
            assert_eq!(count(&log, "events insert"), 1, "retried first: {retried}");
            assert!(note(&tmp, moved).contains("calendarEventId: evt-2"));
            let rows = stored_requests(work).unwrap();
            let ended = rows.iter().all(|row| row.status == OutboxStatus::Synced);
            assert!(ended, "{rows:?}");
        }
    }

    /// The request went to another calendar than the one the scan would choose.
    #[test]
    fn a_moved_note_makes_one_call_when_its_retry_is_refused_again() {
        // The person may move the note back and leave a link at the other path.
        for back in [false, true] {
            moved_note_makes_one_call(back);
        }
    }

    fn moved_note_makes_one_call(back: bool) {
        const OTHER: &str = "c_other@group.calendar.google.com";
        let tmp = fixture();
        let both = CONFIG.replace(
            "      read_only:",
            &format!("        other: {{ id: {OTHER}, label: Other }}\n      read_only:"),
        );
        write(&tmp.path().join("workspace.config.yaml"), &both);
        let (first, moved) = ("tasks/active/focus.md", "tasks/scheduled/focus.md");
        write(&tmp.path().join(first), FOCUS);
        fs::create_dir_all(tmp.path().join("tasks/scheduled")).unwrap();
        let log = tmp.path().join("refused.log");
        let refuses = |name: &str, before: &str| {
            let bin = tmp.path().join(name);
            let script = format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\n{before}\n{}",
                log.display(),
                crate::today_outbox::tests::gws_failure_script(429, "Quota")
                    .trim_start_matches("#!/bin/sh\n"),
            );
            crate::test_support::write_executable_fixture(&bin, script, 0o755).unwrap();
            bin
        };
        let moves = format!("(cd '{}' && mv {first} {moved})", tmp.path().display());
        let work = tmp.path().to_string_lossy().to_string();
        calendar_sync_run(
            work.clone(),
            Some("other".to_string()),
            Some(refuses("gws-moves", &moves).to_string_lossy().to_string()),
            NOW.to_string(),
            false,
        )
        .unwrap();
        assert_eq!(count(&log, "events insert"), 1);

        if back {
            let (first, moved) = (tmp.path().join(first), tmp.path().join(moved));
            fs::rename(&moved, &first).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&first, &moved).unwrap();
            // The retry is not due yet, and the destination is the default one.
            run(&tmp, &refuses("gws-waits", ""), NOW);
            assert_eq!(count(&log, "events insert"), 1);
        }
        let later = "2026-07-21T12:00:00+09:00";
        crate::today_outbox::task_integrations_retry(work.clone(), None, later.into()).unwrap();
        run(&tmp, &refuses("gws-refuses", ""), later);
        assert_eq!(count(&log, "events insert"), 2);
        assert_eq!(count(&log, CHU_AIO), 0);
        assert_eq!(stored_requests(work).unwrap().len(), 1);
    }

    /// `FOCUS` with more header lines.
    fn focus_with(lines: &str) -> String {
        FOCUS.replace("---\n# Body", &format!("{lines}---\n# Body"))
    }

    /// Adopting one of the two would let the sweep delete that event as soon as
    /// the person removes its line.
    #[test]
    fn a_note_with_two_event_ids_is_not_adopted_and_loses_neither_event() {
        for (first, second) in [("123", "right456"), ("right456", "123")] {
            let tmp = fixture();
            let (gws, log) = fake_gws(tmp.path(), "gws", "unused");
            let focus = tmp.path().join("tasks/active/focus.md");
            let lines = [
                format!("calendarEventId: {first}\n"),
                format!("calendar_event_id: {second}\n"),
            ];
            write(&focus, &focus_with(&lines.concat()));
            let outcome = run(&tmp, &gws, NOW);
            assert_eq!((outcome.adopted, outcome.pending), (0, 1), "{outcome:?}");
            let reason = outcome.changes[0].reason.clone().unwrap_or_default();
            assert!(
                reason.contains(first) && reason.contains(second),
                "{reason}"
            );
            assert!(load_ledger(tmp.path()).unwrap().events.is_empty());

            for line in &lines {
                write(&focus, &focus_with(line));
                fs::remove_file(ledger_path(tmp.path())).ok();
                let outcome = run(&tmp, &gws, NOW);
                assert_eq!((outcome.adopted, outcome.pending), (1, 0), "{outcome:?}");
            }
            assert_eq!(count(&log, "events"), 0);
        }
    }

    #[test]
    fn the_sweep_keeps_both_events_of_a_note_that_names_two() {
        let ids = "calendarEventId: 123\ncalendar_event_id: right456\n";
        let untimed = format!("---\ntitle: Focus\n{ids}---\n# Body\n");
        let cancelled = focus_with(&format!("status: cancelled\n{ids}"));
        for raw in [focus_with(ids), cancelled, untimed] {
            let tmp = fixture();
            let (gws, log) = fake_gws(tmp.path(), "gws", "unused");
            let (one, two) = ("tasks/active/one.md", "tasks/active/two.md");
            write(&tmp.path().join(one), &focus_with("calendarEventId: 123\n"));
            write(
                &tmp.path().join(two),
                &focus_with("calendarEventId: right456\n"),
            );
            assert_eq!(run(&tmp, &gws, NOW).adopted, 2);
            fs::remove_file(tmp.path().join(two)).unwrap();
            write(&tmp.path().join(one), &raw);

            let outcome = run(&tmp, &gws, NOW);
            assert_eq!((outcome.deletes, outcome.pending), (0, 1), "{outcome:?}");
            assert_eq!(outcome.changes.len(), 1, "{outcome:?}");
            assert_eq!(load_ledger(tmp.path()).unwrap().events.len(), 2);
            assert_eq!(count(&log, "events"), 0);
        }
    }

    #[test]
    fn a_note_that_names_two_events_or_calendars_is_shown_without_a_ledger() {
        for two in [
            "calendarEventId: 123\ncalendar_event_id: right456",
            "calendarId: one\ncalendar_id: two",
        ] {
            let tmp = fixture();
            let (gws, _) = fake_gws(tmp.path(), "gws", "unused");
            let raw = format!("---\ntitle: Focus\n{two}\n---\n");
            write(&tmp.path().join("tasks/active/focus.md"), &raw);
            let outcome = run(&tmp, &gws, NOW);
            assert_eq!((outcome.pending, outcome.deletes), (1, 0), "{outcome:?}");
            assert_eq!(outcome.changes[0].rel_path, "tasks/active/focus.md");
            assert!(outcome.changes[0].reason.is_some(), "{outcome:?}");
        }
    }

    #[test]
    fn one_event_id_in_both_spellings_is_adopted() {
        let tmp = fixture();
        let (gws, _) = fake_gws(tmp.path(), "gws", "unused");
        write(
            &tmp.path().join("tasks/active/focus.md"),
            &focus_with("calendarEventId: 123\ncalendar_event_id: \"123\"\n"),
        );
        let outcome = run(&tmp, &gws, NOW);
        assert_eq!((outcome.adopted, outcome.pending), (1, 0), "{outcome:?}");
    }

    #[test]
    fn a_moved_note_linked_by_hand_keeps_the_calendar_of_its_request() {
        const OTHER: &str = "c_other@group.calendar.google.com";
        let tmp = fixture();
        let both = CONFIG.replace(
            "      read_only:",
            &format!("        other: {{ id: {OTHER}, label: Other }}\n      read_only:"),
        );
        write(&tmp.path().join("workspace.config.yaml"), &both);
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let lost = tmp.path().join("gws-lost");
        crate::test_support::write_executable_fixture(&lost, "#!/bin/sh\nexit 1\n", 0o755).unwrap();
        let first = calendar_sync_run(
            tmp.path().to_string_lossy().to_string(),
            Some("other".to_string()),
            Some(lost.to_string_lossy().to_string()),
            NOW.to_string(),
            false,
        );
        assert_eq!(first.unwrap().unconfirmed, 1);

        // The person finds the event in the other calendar and moves the note.
        let text = note(&tmp, "tasks/active/focus.md");
        assert!(text.contains("calendarEventInsert: "), "{text}");
        fs::remove_file(tmp.path().join("tasks/active/focus.md")).unwrap();
        let moved = "tasks/scheduled/focus.md";
        let linked = text.replacen("---\n", "---\ncalendarEventId: evt-9\n", 1);
        let (gws, log) = fake_gws(tmp.path(), "gws", "evt-9");
        // Without the line, nothing says which calendar has the event.
        let kept: Vec<&str> = linked
            .lines()
            .filter(|line| !line.starts_with("calendarEventInsert: "))
            .collect();
        let without = kept.join("\n") + "\n";
        write(&tmp.path().join(moved), &without);
        let outcome = run(&tmp, &gws, "2026-07-21T11:00:00+09:00");
        assert_eq!((outcome.adopted, outcome.pending), (0, 1), "{outcome:?}");
        assert!(load_ledger(tmp.path()).unwrap().events.is_empty());
        assert_eq!(note(&tmp, moved), without);
        assert_eq!(count(&log, "evt-9") + count(&log, "events insert"), 0);

        write(&tmp.path().join(moved), &linked);
        let outcome = run(&tmp, &gws, "2026-07-21T12:00:00+09:00");
        assert_eq!(outcome.adopted, 0);
        assert!(load_ledger(tmp.path()).unwrap().events.is_empty());
        let text = note(&tmp, moved);
        assert!(text.contains(&format!("calendarId: {OTHER}")), "{text}");
        assert!(!text.contains("calendarEventInsert: "), "{text}");

        let cancelled = text.replacen("---\n", "---\nstatus: cancelled\n", 1);
        write(&tmp.path().join(moved), &cancelled);
        run(&tmp, &gws, "2026-07-21T13:00:00+09:00");
        assert_eq!(count(&log, CHU_AIO), 0);
    }

    #[test]
    fn a_moved_note_waits_for_the_update_of_its_event() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let (gws, _) = fake_gws(tmp.path(), "gws-first", "evt-2");
        run(&tmp, &gws, NOW);
        let text = note(&tmp, "tasks/active/focus.md").replace("집중 작업", "새 제목");
        write(&tmp.path().join("tasks/active/focus.md"), &text);
        let lost = tmp.path().join("gws-lost");
        crate::test_support::write_executable_fixture(&lost, "#!/bin/sh\nexit 1\n", 0o755).unwrap();
        assert_eq!(run(&tmp, &lost, NOW).patches, 1);

        fs::create_dir_all(tmp.path().join("tasks/archive")).unwrap();
        fs::rename(
            tmp.path().join("tasks/active/focus.md"),
            tmp.path().join("tasks/archive/focus.md"),
        )
        .unwrap();
        let (gws, log) = fake_gws(tmp.path(), "gws", "evt-2");
        let outcome = run(&tmp, &gws, "2026-07-21T12:00:00+09:00");
        assert_eq!((outcome.patches, outcome.pending), (0, 0));
        assert_eq!(count(&log, "events patch"), 1);
        assert_eq!(run(&tmp, &gws, "2026-07-21T13:00:00+09:00").unchanged, 1);
        assert_eq!(count(&log, "events patch"), 1);
    }

    #[test]
    fn a_note_whose_insert_still_runs_is_not_told_to_repair_anything() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let lost = tmp.path().join("gws-lost");
        crate::test_support::write_executable_fixture(&lost, "#!/bin/sh\nexit 1\n", 0o755).unwrap();
        run(&tmp, &lost, NOW);
        let text = note(&tmp, "tasks/active/focus.md");
        write(&tmp.path().join("tasks/active/copy.md"), &text);
        // What the record looks like while gws runs.
        let mut record = list_records(tmp.path()).unwrap().remove(0);
        record.status = OutboxStatus::Syncing;
        crate::today_outbox::write_record(tmp.path(), &record).unwrap();

        let plan = calendar_sync_run(
            tmp.path().to_string_lossy().to_string(),
            None,
            None,
            NOW.to_string(),
            true,
        )
        .unwrap();
        assert_eq!(plan.pending, 2);
        for change in &plan.changes {
            let reason = change.reason.clone().unwrap_or_default();
            assert!(!reason.contains("add the line"), "{reason}");
            assert!(!reason.contains("delete it here"), "{reason}");
            assert!(!reason.contains("googleEventId"), "{reason}");
        }
        let copy = plan
            .changes
            .iter()
            .find(|change| change.rel_path == "tasks/active/copy.md")
            .unwrap();
        let reason = copy.reason.as_deref().unwrap();
        assert!(reason.contains("has no result yet"), "{reason}");
    }

    #[test]
    fn a_held_copy_is_shown_with_its_reason_until_its_line_is_gone() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let lost = tmp.path().join("gws-lost");
        crate::test_support::write_executable_fixture(&lost, "#!/bin/sh\nexit 1\n", 0o755).unwrap();
        run(&tmp, &lost, NOW);
        let text = note(&tmp, "tasks/active/focus.md");
        write(&tmp.path().join("tasks/active/copy.md"), &text);
        let (gws, _) = fake_gws(tmp.path(), "gws", "evt-2");
        let outcome = run(&tmp, &gws, "2026-07-21T12:00:00+09:00");
        assert_eq!(outcome.pending, 2);
        let copy = outcome
            .changes
            .iter()
            .find(|change| change.rel_path == "tasks/active/copy.md")
            .unwrap();
        let reason = copy.reason.as_deref().unwrap();
        assert!(reason.contains("calendarEventInsert: "), "{reason}");
        assert!(reason.contains("delete it here"), "{reason}");
        let report = render_calendar_sync(
            &crate::cli_output::stdout_style(),
            &outcome,
            &[],
            tmp.path(),
        );
        assert!(report.contains("pending tasks/active/copy.md"), "{report}");
    }

    #[test]
    fn the_run_reports_new_events_google_refused() {
        let tmp = fixture();
        queue_task_insert(&tmp);
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let gws = tmp.path().join("gws-gone");
        let script = "#!/bin/sh\necho '{\"error\":{\"code\":404,\"message\":\"gone\"}}'\nexit 1\n";
        crate::test_support::write_executable_fixture(&gws, script, 0o755).unwrap();
        let outcome = run(&tmp, &gws, NOW);
        assert_eq!((outcome.failed, outcome.drained), (1, 0));
        assert_eq!(outcome.problems(), 1);
        let refused: Vec<&str> = outcome
            .changes
            .iter()
            .filter(|change| change.action == "refused")
            .map(|change| change.rel_path.as_str())
            .collect();
        assert_eq!(refused, ["tasks/active/focus.md"]);
        let style = crate::cli_output::stdout_style();
        let report = render_calendar_sync(&style, &outcome, &[], tmp.path());
        assert!(
            report.contains("refused tasks/active/focus.md: "),
            "{report}"
        );
        // The request is gone, so there is no record to look at.
        assert!(!report.contains("Attention"), "{report}");
    }

    /// `focus.md` has an event and a changed time, and Google answered that it does
    /// not have that event. Returns the text of the note.
    fn update_without_an_event(tmp: &tempfile::TempDir, banner: bool) -> String {
        const REL: &str = "tasks/active/focus.md";
        write(&tmp.path().join(REL), FOCUS);
        let (gws, _) = fake_gws(tmp.path(), "gws", "evt-1");
        run(tmp, &gws, NOW);
        let text = note(tmp, REL).replace("T11:00", "T12:00");
        write(&tmp.path().join(REL), &text);
        let gone = tmp.path().join("gws-gone");
        let script = if banner {
            crate::today_outbox::tests::gws_failure_script(404, "gone")
        } else {
            "#!/bin/sh\necho '{\"error\":{\"code\":404,\"message\":\"gone\"}}'\nexit 1\n".into()
        };
        crate::test_support::write_executable_fixture(&gone, script, 0o755).unwrap();
        let outcome = run(tmp, &gone, "2026-07-21T12:00:00+09:00");
        assert_eq!(outcome.patches, 1);
        let shown = outcome.changes.iter().find_map(|row| row.reason.clone());
        assert!(shown.unwrap().contains("item_not_found: "));
        assert_eq!(note(tmp, REL), text);
        text
    }

    fn open_requests(tmp: &tempfile::TempDir) -> Vec<OutboxRecord> {
        let rows = stored_requests(tmp.path().to_string_lossy().into_owned()).unwrap();
        rows.into_iter()
            .filter(|row| row.status != OutboxStatus::Synced)
            .collect()
    }

    #[test]
    fn an_update_of_a_missing_event_waits_and_is_not_queued_twice() {
        let tmp = fixture();
        let text = update_without_an_event(&tmp, false);
        let ledger = fs::read_to_string(ledger_path(tmp.path())).unwrap();
        assert!(ledger.contains("evt-1"), "{ledger}");
        let gone = tmp.path().join("gws-gone");
        let outcome = run(&tmp, &gone, "2026-07-21T13:00:00+09:00");
        assert_eq!((outcome.patches, outcome.inserts), (0, 0));
        assert_eq!(open_requests(&tmp).len(), 1);
        assert_eq!(note(&tmp, "tasks/active/focus.md"), text);

        // The event is there again.
        let (gws, log) = fake_gws(tmp.path(), "gws-next", "evt-2");
        run(&tmp, &gws, "2026-07-21T15:00:00+09:00");
        assert!(open_requests(&tmp).is_empty());
        let outcome = run(&tmp, &gws, "2026-07-21T16:00:00+09:00");
        assert_eq!(outcome.unchanged, 1);
        assert_eq!((count(&log, "patch"), count(&log, "insert")), (1, 0));
        assert_eq!(note(&tmp, "tasks/active/focus.md"), text);
    }

    #[test]
    fn a_missing_event_is_made_again_once_after_its_id_was_taken_out_of_the_note() {
        for banner in [false, true] {
            let tmp = fixture();
            let text = update_without_an_event(&tmp, banner);
            let held = open_requests(&tmp).remove(0);
            write(
                &tmp.path().join("tasks/active/focus.md"),
                &text.replace("calendarEventId: evt-1\n", ""),
            );
            let (gws, log) = fake_gws(tmp.path(), "gws-next", "evt-2");
            // Google answers for the event that is gone as it does for a real one.
            let gone = if banner {
                "echo 'Using keyring backend: keyring' >&2; "
            } else {
                ""
            };
            let script = fs::read_to_string(&gws).unwrap().replace(
                "echo '{\"id\"",
                &format!(
                    "case \"$*\" in *'events delete'*) {gone}echo '{{\"error\":{{\"code\":410}}}}'; exit 1;; esac\necho '{{\"id\""
                ),
            );
            crate::test_support::write_executable_fixture(&gws, script, 0o755).unwrap();
            run(&tmp, &gws, "2026-07-21T15:00:00+09:00");
            for now in ["2026-07-21T16:00:00+09:00", "2026-07-21T17:00:00+09:00"] {
                run(&tmp, &gws, now);
            }
            // The old event is gone, so its delete ends.
            assert!(open_requests(&tmp).is_empty());
            let logged = fs::read_to_string(&log).unwrap();
            assert_eq!(count(&log, "events insert"), 1, "{logged}");
            assert_eq!(count(&log, "events patch"), 0, "{logged}");
            assert_eq!(count(&log, "events delete"), 1, "{logged}");
            assert!(note(&tmp, "tasks/active/focus.md").contains("calendarEventId: evt-2"));
            let outcome = run(&tmp, &gws, "2026-07-21T18:00:00+09:00");
            assert_eq!((outcome.unchanged, outcome.inserts), (1, 0));
            assert_eq!((outcome.deletes, outcome.drained), (0, 0));
            assert_eq!(count(&log, "events insert"), 1);
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_calendar_folder_that_leads_to_tasks_plans_each_note_once() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let calendar = tmp.path().join("calendar");
        let _ = fs::remove_dir_all(&calendar);
        std::os::unix::fs::symlink("tasks/active", &calendar).unwrap();
        let (gws, log) = fake_gws(tmp.path(), "gws", "evt-1");
        let script = fs::read_to_string(&gws).unwrap().replace(
            "echo '{\"id\"",
            "echo '{\"error\":{\"code\":429,\"message\":\"Quota exceeded\"}}'; exit 1\necho '{\"id\"",
        );
        crate::test_support::write_executable_fixture(&gws, script, 0o755).unwrap();
        let outcome = run(&tmp, &gws, NOW);
        assert_eq!((outcome.scanned, outcome.inserts), (1, 1));
        assert_eq!(count(&log, "events insert"), 1);
    }

    #[test]
    fn a_new_event_that_waits_for_an_unreadable_record_is_shown_with_its_reason() {
        let tmp = fixture();
        queue_task_insert(&tmp);
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        write(&tmp.path().join(".maru/today/outbox/broken.json"), "{");
        let (gws, log) = fake_gws(tmp.path(), "gws", "evt-1");
        let outcome = run(&tmp, &gws, NOW);
        // It is tried again later, so it counts as failed and not as held.
        assert_eq!((outcome.inserts, outcome.failed), (1, 1));
        assert_eq!(count(&log, "insert"), 0);
        let shown = outcome
            .changes
            .iter()
            .find(|change| change.action == "failed" && change.rel_path == "tasks/active/focus.md")
            .unwrap();
        let reason = shown.reason.as_deref().unwrap();
        assert!(reason.contains("broken.json"), "{reason}");
    }

    #[test]
    fn a_request_held_or_failed_in_this_run_is_shown_with_its_reason() {
        let lost = "#!/bin/sh\nexit 1\n";
        let busy =
            "#!/bin/sh\necho '{\"error\":{\"code\":429,\"message\":\"slow down\"}}'\nexit 1\n";
        for (script, action, reason) in [
            (lost, "held", "calendarEventInsert"),
            (busy, "failed", "slow down"),
        ] {
            let tmp = fixture();
            queue_task_insert(&tmp);
            write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
            let gws = tmp.path().join("gws");
            crate::test_support::write_executable_fixture(&gws, script, 0o755).unwrap();
            let outcome = run(&tmp, &gws, NOW);
            assert_eq!(outcome.pending, 0, "{action}");
            let shown = |rel: &str| {
                outcome
                    .changes
                    .iter()
                    .find(|change| change.action == action && change.rel_path == rel)
                    .and_then(|change| change.reason.clone())
                    .unwrap_or_default()
            };
            let event = shown("tasks/active/focus.md");
            assert!(event.contains(reason), "{action}: {event}");
            assert!(shown("tasks/active/todo.md").is_empty(), "{action}");
            // The report says it once, although the record is listed as well.
            let report = render_calendar_sync(
                &crate::cli_output::stdout_style(),
                &outcome,
                &problem_records(tmp.path()),
                tmp.path(),
            );
            let line = crate::cli_output::sanitize_terminal_text(&event);
            let listed = format!("{line} (tasks/active/focus.md)");
            assert_eq!(report.matches(listed.as_str()).count(), 1, "{report}");
            let again = format!("{action} tasks/active/focus.md:");
            assert!(!report.contains(&again), "{report}");
        }
    }

    #[test]
    fn a_web_change_that_waits_for_its_receipt_is_held_when_the_person_sends_it() {
        let tmp = fixture();
        queue_task_insert(&tmp);
        let mut record = list_records(tmp.path()).unwrap().remove(0);
        record.web_action_id = Some("6f2c1f0e-3f0c-4a55-9d0b-0a4a7a1f7c11".into());
        let path = tmp
            .path()
            .join(".maru/today/outbox")
            .join(format!("{}.json", record.id));
        write(&path, &serde_json::to_string(&record).unwrap());
        let (gws, log) = fake_gws(tmp.path(), "gws", "new-1");
        let outcome = run(&tmp, &gws, NOW);
        // A web change is a task request, so the sync does not look at it.
        assert_eq!((outcome.problems(), outcome.changes.len()), (0, 0));
        let sent = send_chosen(&tmp, &gws, &record.id);
        assert_eq!((sent.blocked, sent.sign_in_required), (1, false));
        assert_eq!(count(&log, "insert"), 0);
        let held = &sent.unfinished[0];
        assert_eq!(held.state.label(), "held");
        assert_eq!(held.rel_path, "tasks/active/todo.md");
        assert!(held.reason.starts_with("Receipt 6f2c"), "{}", held.reason);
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
    fn a_run_without_gws_still_has_a_result_to_print() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let work = tmp.path().to_string_lossy().to_string();
        let missing = tmp.path().join("no-gws").to_string_lossy().to_string();
        let args = |json: bool| {
            let mut args = vec!["--work", &work, "--gws", &missing];
            args.extend(json.then_some("--json"));
            args.into_iter().map(String::from).collect::<Vec<_>>()
        };
        let (outcome, error) = sync_reporting(
            work.clone(),
            None,
            Some(missing.clone()),
            NOW.to_string(),
            false,
        )
        .unwrap();
        let error = error.unwrap();
        assert!(error.starts_with("cli_missing: "), "{error}");
        assert!(error.contains(&missing), "{error}");
        // Nothing failed or is held, so the counts alone do not show the problem.
        assert_eq!((outcome.inserts, outcome.problems()), (1, 0));
        let printed = run_output(&outcome, true, true, tmp.path()).unwrap();
        let printed: serde_json::Value = serde_json::from_str(&printed).unwrap();
        assert_eq!(printed["inserts"], 1);
        let changes = printed["changes"].as_array().unwrap();
        let left = changes
            .iter()
            .find(|change| change["action"] == "not sent")
            .unwrap();
        assert_eq!(left["relPath"], "tasks/active/focus.md");
        assert_eq!(left["reason"], error);
        assert_eq!(run_output(&outcome, true, false, tmp.path()), None);
        assert_eq!(run_calendar_sync(&args(true)), 1);
        assert_eq!(run_calendar_sync(&args(false)), 1);
        // The button of the app still gets the error alone.
        let same = calendar_sync_run(work, None, Some(missing.clone()), NOW.to_string(), false);
        assert_eq!(same, Err(error));
    }

    #[test]
    fn a_list_that_cannot_be_read_after_the_sending_hides_no_result() {
        const EARLY: &str = "2026-07-21T12:00:01+09:00";
        const DUE: &str = "2026-07-21T13:00:00+09:00";
        // What the insert of the new note leaves in the place of the folder.
        for (left, retried) in [
            ("mv outbox moved; echo x > outbox", false),
            ("mv outbox moved", false),
            ("mv outbox moved; mkdir outbox", false),
            ("for f in outbox/*; do echo x > \"$f\"; done", false),
            ("mv outbox moved; echo x > outbox", true),
            ("mv outbox moved", true),
            ("mv outbox moved; mkdir outbox", true),
            ("for f in outbox/*; do echo x > \"$f\"; done", true),
        ] {
            let tmp = fixture();
            // The changed time of this event waits for its next try.
            update_without_an_event(&tmp, false);
            write(&tmp.path().join("tasks/active/new.md"), FOCUS);
            let work = tmp.path().to_string_lossy().to_string();
            let bin = tmp.path().join("gws-breaks-the-outbox");
            let script = format!(
                "#!/bin/sh\nset -e\ncase \"$*\" in\n*'events insert'*)\ncd \"$(dirname \"$0\")/.maru/today\"\n{left}\necho '{{\"id\":\"ev-1\"}}' ;;\n*) echo '{{\"id\":\"evt-1\"}}' ;;\nesac\n"
            );
            crate::test_support::write_executable_fixture(&bin, script, 0o755).unwrap();
            let gws = bin.to_string_lossy().to_string();
            let now = if retried { DUE } else { EARLY };
            let (outcome, error) =
                sync_reporting(work, None, Some(gws), now.to_string(), false).unwrap();
            let case = format!("{left}, retried {retried}: {outcome:?}");
            assert!(error.is_some(), "{case}");
            // Google confirmed both, although Maru could not store the new one.
            let sent = (outcome.sent.inserts, outcome.sent.patches);
            assert_eq!(sent, (1, usize::from(retried)), "{case}");
            assert_eq!(outcome.drained, usize::from(retried), "{case}");
            assert_eq!(outcome.blocked, 1, "{case}");
            // Only a request that this run ended is no longer waited for.
            assert_eq!(outcome.pending, usize::from(!retried), "{case}");
            let printed = run_output(&outcome, true, true, tmp.path()).unwrap();
            assert!(printed.contains("tasks/active/new.md"), "{printed}");
            assert_eq!(
                printed.contains("tasks/active/focus.md"),
                !retried,
                "{printed}"
            );
        }
    }

    /// Run once with a gws that moves the outbox away during `call` and then
    /// answers as given.
    fn run_that_loses_the_outbox(
        tmp: &tempfile::TempDir,
        call: &str,
        answer: &str,
    ) -> CalendarSyncOutcome {
        let bin = tmp.path().join("gws-moves-the-outbox");
        let script = format!(
            "#!/bin/sh\nset -e\ncase \"$*\" in\n*'{call}'*)\ncd \"$(dirname \"$0\")/.maru/today\"\nmv outbox moved\n{answer} ;;\nesac\n"
        );
        crate::test_support::write_executable_fixture(&bin, script, 0o755).unwrap();
        let (outcome, error) = sync_reporting(
            tmp.path().to_string_lossy().to_string(),
            None,
            Some(bin.to_string_lossy().to_string()),
            "2026-07-21T13:00:00+09:00".to_string(),
            false,
        )
        .unwrap();
        assert!(error.is_some(), "{outcome:?}");
        outcome
    }

    #[test]
    fn an_insert_nobody_knows_about_is_unconfirmed_also_when_it_cannot_be_stored() {
        for (answer, counts) in [
            ("echo '{}'", (1, 1, 0)),
            ("echo 'connection reset' >&2; exit 1", (1, 1, 0)),
            // Google refused these, so there is nothing to look for.
            (
                "echo '{\"error\":{\"code\":400,\"message\":\"bad\"}}'; exit 1",
                (0, 0, 1),
            ),
            (
                "echo '{\"error\":{\"code\":401,\"message\":\"Invalid Credentials\"}}'; exit 1",
                (1, 0, 0),
            ),
        ] {
            let tmp = fixture();
            write(&tmp.path().join("tasks/active/new.md"), FOCUS);
            let outcome = run_that_loses_the_outbox(&tmp, "events insert", answer);
            assert_eq!(
                (outcome.blocked, outcome.unconfirmed, outcome.failed),
                counts,
                "{answer}: {outcome:?}"
            );
            assert_eq!(outcome.sent, SentCounts::default(), "{answer}");
            let told = (outcome.changes.iter())
                .filter_map(|change| change.reason.as_deref())
                .any(|reason| reason.contains("Google may have created this item"));
            assert_eq!(told, counts.1 == 1, "{answer}: {outcome:?}");
            // The answer of Google stays beside the reason of the computer.
            let refused = answer.contains("code");
            assert_eq!(outcome.sign_in_required, answer.contains("401"), "{answer}");
            let reason = (outcome.changes.iter())
                .find(|change| ["held", "failed"].contains(&change.action.as_str()))
                .and_then(|change| change.reason.as_deref())
                .unwrap();
            assert_eq!(reason.contains("\"code\""), refused, "{reason}");
            let folder = tmp.path().canonicalize().unwrap();
            let folder = folder.join(".maru/today/outbox");
            let advice = format!("The folder {} was moved", folder.display());
            assert!(reason.contains(&advice), "{reason}");
            assert!(reason.contains("Put the original folder back"), "{reason}");
            let look = reason.contains("look for this item in Google Calendar before");
            assert_eq!(look, !refused, "{reason}");
        }
    }

    #[test]
    fn a_finished_event_does_not_wait_when_an_older_outbox_came_back() {
        use crate::atomic_file::PathTransactionTestHook;
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/new.md"), FOCUS);
        // The request waits from a run without gws.
        let stopped = calendar_sync_run(
            tmp.path().to_string_lossy().to_string(),
            None,
            Some(tmp.path().join("no-gws").to_string_lossy().to_string()),
            NOW.to_string(),
            false,
        );
        assert!(stopped.is_err() && list_records(tmp.path()).unwrap().len() == 1);
        let work = tmp.path().canonicalize().unwrap();
        let today = work.join(".maru/today");
        let gws = tmp.path().join("gws-copies-the-outbox");
        crate::test_support::write_executable_fixture(
            &gws,
            "#!/bin/sh\nset -e\ncd \"$(dirname \"$0\")/.maru/today\"\ncp -R outbox older\necho '{\"id\":\"ev-1\"}'\n",
            0o755,
        )
        .unwrap();
        let swap =
            PathTransactionTestHook::new(work, "recorded:task_integrations_drain", move || {
                fs::rename(today.join("outbox"), today.join("newer")).unwrap();
                fs::rename(today.join("older"), today.join("outbox")).unwrap();
            });
        let (outcome, _) = sync_reporting(
            tmp.path().to_string_lossy().to_string(),
            None,
            Some(gws.to_string_lossy().to_string()),
            NOW.to_string(),
            false,
        )
        .unwrap();
        drop(swap);
        assert_eq!(
            (outcome.sent.inserts, outcome.pending),
            (1, 0),
            "{outcome:?}"
        );
    }

    #[test]
    fn a_recovered_insert_keeps_its_advice_when_the_outbox_is_gone() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let lost = tmp.path().join("gws-lost");
        crate::test_support::write_executable_fixture(&lost, "#!/bin/sh\nexit 1\n", 0o755).unwrap();
        run(&tmp, &lost, NOW);
        // An earlier run ended while gws was sending this one.
        let mut record = list_records(tmp.path()).unwrap().remove(0);
        record.status = OutboxStatus::Syncing;
        crate::today_outbox::write_record(tmp.path(), &record).unwrap();
        write(&tmp.path().join("tasks/active/new.md"), FOCUS);
        let outcome = run_that_loses_the_outbox(&tmp, "events insert", "echo '{\"id\":\"ev-1\"}'");
        let recovered = (outcome.changes.iter())
            .find(|change| change.rel_path == "tasks/active/focus.md")
            .unwrap_or_else(|| panic!("{outcome:?}"));
        let reason = recovered.reason.as_deref().unwrap_or_default();
        assert!(
            reason.contains("Google may have created this item"),
            "{outcome:?}"
        );
    }

    #[test]
    fn a_change_google_confirmed_does_not_keep_the_reason_of_an_earlier_try() {
        let tmp = fixture();
        update_without_an_event(&tmp, false);
        let outcome = run_that_loses_the_outbox(&tmp, "events patch", "echo '{\"id\":\"evt-1\"}'");
        assert_eq!(
            (outcome.sent.patches, outcome.blocked, outcome.pending),
            (1, 1, 1),
            "{outcome:?}"
        );
        let [change] = &outcome.changes[..] else {
            panic!("one row for the note: {outcome:?}");
        };
        let reason = change.reason.as_deref().unwrap();
        assert!(
            reason.starts_with("provider_succeeded_local_commit_failed:"),
            "{reason}"
        );
        assert!(!reason.contains("item_not_found"), "{reason}");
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
            stored_requests(tmp.path().to_string_lossy().to_string())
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
    fn an_event_id_of_digits_without_quotes_is_the_link_of_its_note() {
        for key in ["calendarEventId", "calendar_event_id"] {
            let tmp = fixture();
            let (gws, log) = fake_gws(tmp.path(), "gws-ok", "evt-new");
            let path = tmp.path().join("tasks/active/focus.md");
            let linked = FOCUS.replacen("---\n", &format!("---\n{key}: 678\n"), 1);
            write(&path, &linked);
            run(&tmp, &gws, NOW);
            write(&path, &linked.replace("T10:00", "T09:00"));
            let outcome = run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
            assert_eq!((outcome.patches, outcome.inserts), (1, 0), "{key}");
            let logged = fs::read_to_string(&log).unwrap();
            assert!(logged.contains(r#""eventId":"678""#), "{logged}");
            assert!(logged.contains("T09:00:00"), "{logged}");
            assert_eq!(count(&log, "events insert"), 0, "{key}");
        }
    }

    /// YAML reads `0o123456` without quotes as the number 42798.
    #[test]
    fn an_event_id_that_yaml_reads_as_a_number_keeps_its_spelling() {
        const ID: &str = "0o123456";
        for quoted in [true, false] {
            let tmp = fixture();
            let (gws, log) = fake_gws(tmp.path(), "gws-ok", ID);
            let path = tmp.path().join("tasks/active/focus.md");
            write(&path, FOCUS);
            run(&tmp, &gws, NOW);
            let mut linked = note(&tmp, "tasks/active/focus.md");
            let line = format!("calendarEventId: \"{ID}\"\n");
            assert!(linked.contains(&line), "{linked}");
            if !quoted {
                linked = linked.replace(&line, &format!("calendarEventId: {ID}\n"));
                write(&path, &linked);
            }
            let same = run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
            assert_eq!(
                (same.inserts, same.patches, same.deletes),
                (0, 0, 0),
                "quoted: {quoted}"
            );
            write(&path, &linked.replace("T10:00", "T09:00"));
            let edited = run(&tmp, &gws, "2026-07-21T09:10:00+09:00");
            assert_eq!((edited.patches, edited.deletes), (1, 0), "quoted: {quoted}");
            let logged = fs::read_to_string(&log).unwrap();
            assert!(logged.contains(&format!(r#""eventId":"{ID}""#)), "{logged}");
            assert!(!logged.contains("42798"), "{logged}");
            assert_eq!(count(&log, "events insert"), 1, "quoted: {quoted}");
        }
    }

    /// Every write into the note after a call compares the text it read, so an
    /// edit that lands in between stays and the next run finishes the write.
    #[test]
    fn an_edit_during_the_write_after_a_call_is_kept() {
        const REL: &str = "tasks/active/focus.md";
        const EDIT: &str = "A line written meanwhile.\n";
        for (name, body, change) in [
            ("insert", "echo '{\"id\":\"evt-1\"}'\n", None),
            (
                "delete",
                "exit 0\n",
                Some(("calendarStart", "earlierStart")),
            ),
        ] {
            let tmp = fixture();
            let path = tmp.path().canonicalize().unwrap().join(REL);
            write(&path, FOCUS);
            let (ok, log) = fake_gws(tmp.path(), "gws-ok", "evt-1");
            if let Some((from, to)) = change {
                run(&tmp, &ok, NOW);
                write(&path, &note(&tmp, REL).replace(from, to));
            }
            let gws = tmp.path().join("gws");
            let called = tmp.path().join("called");
            let script = format!("#!/bin/sh\n: > '{}'\n{body}", called.display());
            crate::test_support::write_executable_fixture(&gws, script, 0o755).unwrap();
            let target = path.clone();
            let hook = crate::atomic_file::PathTransactionTestHook::new(
                path.clone(),
                "task-before-replace",
                move || {
                    let raw = fs::read_to_string(&target).unwrap();
                    if called.exists() && !raw.contains(EDIT) {
                        fs::write(&target, raw + EDIT).unwrap();
                    }
                },
            );
            let outcome = run(&tmp, &gws, "2026-07-21T12:00:00+09:00");
            drop(hook);
            assert_eq!(outcome.failed, 1, "{name}");
            let text = note(&tmp, REL);
            assert!(text.contains(EDIT), "{name}: {text}");

            run(&tmp, &ok, "2026-07-21T15:00:00+09:00");
            // The insert is not repeated and its ID is written without a call.
            assert_eq!(
                (count(&log, "events insert"), count(&log, "events patch")),
                match name {
                    "insert" => (0, 0),
                    _ => (1, 0),
                },
                "{name}"
            );
            let left = stored_requests(tmp.path().to_string_lossy().into_owned()).unwrap();
            assert!(
                left.iter().all(|row| row.status == OutboxStatus::Synced),
                "{name}: {left:?}"
            );
            let text = note(&tmp, REL);
            assert!(text.contains(EDIT), "{name}: {text}");
            assert_eq!(
                text.contains("calendarEventId: evt-1"),
                name != "delete",
                "{name}: {text}"
            );
        }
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
    fn calendar_sync_asks_for_a_sign_in_only_after_a_sign_in_failure() {
        for (code, sign_in) in [(400, false), (401, true)] {
            let tmp = fixture();
            write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
            let failing = tmp.path().join("gws-failure");
            crate::test_support::write_executable_fixture(
                &failing,
                &crate::today_outbox::tests::gws_failure_script(code, "synthetic"),
                0o755,
            )
            .unwrap();
            let outcome = run(&tmp, &failing, NOW);
            let blocked = usize::from(sign_in);
            assert_eq!(
                (outcome.blocked, outcome.failed, outcome.sign_in_required),
                (blocked, 1 - blocked, sign_in)
            );
        }
    }

    #[test]
    fn calendar_sync_auth_failure_blocks_and_retries_through_outbox() {
        let tmp = fixture();
        write(&tmp.path().join("tasks/active/focus.md"), FOCUS);
        let denied = tmp.path().join("gws-denied");
        crate::test_support::write_executable_fixture(
            &denied,
            crate::today_outbox::tests::gws_failure_script(401, "Invalid Credentials"),
            0o755,
        )
        .unwrap();
        let outcome = run(&tmp, &denied, NOW);
        assert_eq!(
            (outcome.inserts, outcome.blocked, outcome.drained),
            (1, 1, 0)
        );
        let work_path = tmp.path().to_string_lossy().to_string();
        let records = stored_requests(work_path.clone()).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, OutboxStatus::AuthBlocked);
        assert_eq!(records[0].op, OutboxOp::CalendarUpsert);
        assert!(!note(&tmp, "tasks/active/focus.md").contains("calendarEventId"));

        // A second run does not queue a duplicate while the record is blocked.
        let again = run(&tmp, &denied, "2026-07-21T09:05:00+09:00");
        assert_eq!((again.inserts, again.pending), (0, 1));
        assert_eq!(stored_requests(work_path.clone()).unwrap().len(), 1);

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
            (0, 0, 1)
        );
        assert_eq!(count(&log, "events insert"), 1);
        assert!(note(&tmp, "tasks/active/focus.md").contains("calendarEventId: evt-1"));
        assert_eq!(
            stored_requests(work_path).unwrap()[0].status,
            OutboxStatus::Synced
        );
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
        let mut record = stored_requests(work_path.clone()).unwrap().remove(0);
        assert_eq!(record.google_task_id, "evt-1");
        record.status = OutboxStatus::RetryNeeded;
        record.link_pending = Some(true);
        record.next_retry_at = None;
        crate::today_outbox::write_record(tmp.path(), &record).unwrap();
        let line = format!("calendarEventInsert: {}\ncalendarStart", record.id);
        write(
            &tmp.path().join("tasks/active/focus.md"),
            &FOCUS.replace("calendarStart", &line),
        );
        fs::remove_file(ledger_path(tmp.path())).unwrap();

        let outcome = run(&tmp, &gws, "2026-07-21T09:05:00+09:00");
        // The note looks new, but its in-flight record wins: no second insert.
        assert_eq!(
            (outcome.inserts, outcome.pending, outcome.drained),
            (0, 0, 1)
        );
        assert_eq!(count(&log, "events insert"), 1);
        // The ID is written without a call; the next run sends the note once,
        // because Maru cannot know which text the insert had.
        assert_eq!(count(&log, "events patch"), 0);
        assert!(note(&tmp, "tasks/active/focus.md").contains("calendarEventId: evt-1"));
        assert!(load_ledger(tmp.path())
            .unwrap()
            .events
            .contains_key("evt-1"));
        let after = run(&tmp, &gws, "2026-07-21T09:10:00+09:00");
        assert_eq!((after.inserts, after.patches), (0, 1));
        let last = run(&tmp, &gws, "2026-07-21T09:15:00+09:00");
        assert_eq!((last.inserts, last.patches, last.unchanged), (0, 0, 1));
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
        assert!(stored_requests(tmp.path().to_string_lossy().to_string())
            .unwrap()
            .is_empty());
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
