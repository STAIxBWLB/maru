// Agent registry. An agent is a *named preset for one AI dispatch*: a skill
// binding + a backend runtime + a permission mode + a prompt. It is not a
// schedule (timing lives in `<work>/.maru/schedules.json`, which now carries an
// optional `agentId`) and it is not a skill (a skill has no backend).
//
// Storage is global — `~/.maru/agents.json` — because `maru_dir::GLOBAL_SETTINGS_PATHS`
// already treats the whole `["ai"]` block (defaultRuntime, permissionMode,
// commandOverrides) as user-global, and an agent is that block with a name on
// it. A user has one "회의록 정리" agent, not one per workspace.
//
// Builtins are a `const` array here, never a file, so an app upgrade has
// nothing to clobber. The user layer stores a *sparse patch* per builtin:
//
//   { "version": 1,
//     "agents":    [ /* user-created, full records */ ],
//     "overrides": { "inbox-triage": { "runtime": "codex" } } }
//
// On load, every field the user did not touch picks up the new seed value and
// every field they did touch survives. `skill_host` needs its SHA-256
// stored-hash dance (store.rs) because skills are opaque files edited by
// external tools; agents are structured records we fully own, so field-level
// provenance is free.
//
// Seeds never create schedules: scheduling autonomous AI is gated by
// `require_approval(.., "scheduler.add")` and shipping a JSON file must not
// bypass that gate. `recommended_schedule` only pre-fills the add dialog.

use crate::atomic_file::{
    with_path_transactions, write_atomic, PathTransactionLease, PathTransactionRequest,
};
use crate::skill_host::fs::maru_home;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

const AGENTS_FILE_VERSION: u32 = 1;

/// Fields of a builtin a user may override. `skillName` and `kind` are not in
/// the list on purpose: a call site is bound to its agent's output contract, so
/// re-pointing a builtin at another skill would break the feature that consumes
/// it rather than customize it.
const OVERRIDABLE_FIELDS: &[&str] = &["runtime", "permissionMode", "prompt", "enabled"];

const RUNTIMES: &[&str] = &["inherit", "claude", "codex", "kimi", "kiro"];
const PERMISSION_MODES: &[&str] = &[
    "inherit",
    "plan",
    "acceptEdits",
    "default",
    "bypassPermissions",
    "auto-review",
];
const KINDS: &[&str] = &["background", "inline"];

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedSchedule {
    pub hour: u32,
    pub minute: u32,
    /// 0 = Sunday .. 6 = Saturday; empty means daily.
    pub days_of_week: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRecord {
    pub id: String,
    /// i18n key — builtins only. Renderer: labelKey ? t(labelKey) : (label ?? id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_key: Option<String>,
    /// Literal label — user agents only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Skill *name* ("inbox-process"), resolved to the composite registry id at
    /// run time. Registry ids are `<sourceId>::<name>` and machine-local; names
    /// are portable. Empty for `kind == "inline"`.
    #[serde(default)]
    pub skill_name: String,
    /// "inherit" resolves to `ai.defaultRuntime`.
    pub runtime: String,
    /// "inherit" resolves to `ai.permissionMode`.
    pub permission_mode: String,
    #[serde(default)]
    pub prompt: String,
    /// "background" = tracked, stoppable mission. "inline" = request/response.
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Derived on load; never read from disk (a user file cannot forge these).
    #[serde(default, skip_deserializing)]
    pub builtin: bool,
    #[serde(default, skip_deserializing)]
    pub customized: bool,
    /// Derived from the seed. Pre-fills the "일정 추가" dialog; creating the
    /// schedule still goes through the `scheduler.add` approval.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub recommended_schedule: Option<RecommendedSchedule>,
}

fn default_kind() -> String {
    "background".to_string()
}

fn default_true() -> bool {
    true
}

fn default_version() -> u32 {
    AGENTS_FILE_VERSION
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentsFile {
    #[serde(default = "default_version")]
    version: u32,
    /// User-created agents only.
    #[serde(default)]
    agents: Vec<AgentRecord>,
    /// builtin id -> sparse patch of changed fields.
    #[serde(default)]
    overrides: BTreeMap<String, JsonValue>,
}

// ---------------------------------------------------------------------------
// Seeds
// ---------------------------------------------------------------------------

struct AgentSeed {
    id: &'static str,
    label_key: &'static str,
    skill_name: &'static str,
    prompt: &'static str,
    kind: &'static str,
    permission_mode: &'static str,
    enabled: bool,
    /// (hour, minute, days_of_week) — empty days means daily.
    schedule: Option<(u32, u32, &'static [u32])>,
}

/// Every AI feature Maru ships. Recurring vault and Git automations are not
/// seeded here (maru#691): users add them as their own agents. Read-only and proposal-only agents ship enabled; anything
/// that pushes to a remote or sends a message ships disabled. `enabled` only
/// makes an agent visible and runnable — nothing fires until the user attaches
/// a schedule through the approval dialog.
const SEEDS: &[AgentSeed] = &[
    AgentSeed {
        id: "inbox-triage",
        label_key: "agents.builtin.inboxTriage",
        skill_name: "inbox-process",
        prompt: "",
        kind: "background",
        permission_mode: "inherit",
        // Feature-bound: the Inbox pane builds the prompt from the selected
        // entries, so there is no schedule to recommend. Scheduling it means
        // typing an explicit prompt ("extract-tasks") in the add dialog.
        enabled: true,
        schedule: None,
    },
    AgentSeed {
        id: "inbox-classify",
        label_key: "agents.builtin.inboxClassify",
        skill_name: "",
        prompt: "",
        kind: "inline",
        permission_mode: "inherit",
        enabled: true,
        schedule: None,
    },
    AgentSeed {
        id: "meeting-notes",
        label_key: "agents.builtin.meetingNotes",
        skill_name: "meeting-notes",
        prompt: "",
        kind: "background",
        permission_mode: "inherit",
        enabled: true,
        schedule: None,
    },
    AgentSeed {
        id: "meeting-source-review",
        label_key: "agents.builtin.meetingSourceReview",
        skill_name: "meeting-source-review",
        prompt: "외부 회의록의 참가자 맥락과 요약을 검토하고, 근거가 있는 수정 제안만 반환. 원문 파일을 수정하거나 회의록 파일을 생성하지 말 것.",
        kind: "background",
        permission_mode: "plan",
        enabled: true,
        schedule: None,
    },
    AgentSeed {
        id: "task-extract",
        label_key: "agents.builtin.taskExtract",
        skill_name: "task-management",
        prompt: "",
        kind: "background",
        permission_mode: "inherit",
        enabled: true,
        schedule: None,
    },
    AgentSeed {
        id: "ideation-draft",
        label_key: "agents.builtin.ideationDraft",
        skill_name: "ideation-drafts",
        prompt: "",
        kind: "background",
        permission_mode: "inherit",
        enabled: true,
        schedule: None,
    },
    AgentSeed {
        id: "commit-message",
        label_key: "agents.builtin.commitMessage",
        skill_name: "",
        prompt: "",
        kind: "inline",
        permission_mode: "inherit",
        enabled: true,
        schedule: None,
    },
];

pub(crate) fn builtin_skill_names() -> impl Iterator<Item = &'static str> {
    let mut seen = BTreeSet::new();
    SEEDS
        .iter()
        .map(|seed| seed.skill_name.trim())
        .filter(move |name| !name.is_empty() && seen.insert(*name))
}

fn seed_record(seed: &AgentSeed) -> AgentRecord {
    AgentRecord {
        id: seed.id.to_string(),
        label_key: Some(seed.label_key.to_string()),
        label: None,
        description: None,
        skill_name: seed.skill_name.to_string(),
        runtime: "inherit".to_string(),
        permission_mode: seed.permission_mode.to_string(),
        prompt: seed.prompt.to_string(),
        kind: seed.kind.to_string(),
        enabled: seed.enabled,
        builtin: true,
        customized: false,
        recommended_schedule: seed
            .schedule
            .map(|(hour, minute, days)| RecommendedSchedule {
                hour,
                minute,
                days_of_week: days.to_vec(),
            }),
    }
}

fn find_seed(id: &str) -> Option<&'static AgentSeed> {
    SEEDS.iter().find(|seed| seed.id == id)
}

// ---------------------------------------------------------------------------
// Storage
// ---------------------------------------------------------------------------

fn agents_path() -> Result<PathBuf, String> {
    Ok(maru_home()?.join("agents.json"))
}

fn agents_mutation_paths() -> Result<Vec<PathBuf>, String> {
    Ok(vec![agents_path()?])
}

fn agents_transaction<T>(
    work: impl FnOnce(&PathTransactionLease) -> Result<T, String>,
) -> Result<T, String> {
    with_path_transactions(PathTransactionRequest::new(agents_mutation_paths()?)?, work)
}

/// Test-only: saves a user (non-seed) agent that can run standalone, so
/// headless run and job tests do not depend on a shipped seed.
#[cfg(test)]
pub(crate) fn write_test_standalone_agent(id: &str, skill_name: &str, enabled: bool) {
    let mut file = load_file().unwrap();
    file.agents.retain(|agent| agent.id != id);
    file.agents.push(AgentRecord {
        id: id.to_string(),
        label_key: None,
        label: Some(format!("Fixture {id}")),
        description: None,
        skill_name: skill_name.to_string(),
        runtime: "inherit".to_string(),
        permission_mode: "inherit".to_string(),
        prompt: "Fixture standalone prompt. Report only.".to_string(),
        kind: "background".to_string(),
        enabled,
        builtin: false,
        customized: false,
        recommended_schedule: None,
    });
    save_file(&file).unwrap();
}

fn load_file() -> Result<AgentsFile, String> {
    let path = agents_path()?;
    match fs::metadata(&path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return Err(format!(
                "Cannot read {}: expected a regular file",
                path.display()
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AgentsFile {
                version: AGENTS_FILE_VERSION,
                ..AgentsFile::default()
            });
        }
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    }
    let raw = fs::read_to_string(&path)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    // A corrupt file surfaces an error rather than being silently replaced:
    // agents are user data.
    serde_json::from_str(&raw).map_err(|err| format!("Cannot parse {}: {err}", path.display()))
}

#[cfg(test)]
fn save_file(file: &AgentsFile) -> Result<(), String> {
    let bytes =
        serde_json::to_vec_pretty(file).map_err(|err| format!("Cannot serialize agents: {err}"))?;
    write_atomic(&agents_path()?, &bytes)
}

fn save_file_in_transaction(file: &AgentsFile, lease: &PathTransactionLease) -> Result<(), String> {
    lease.ensure_covered(agents_mutation_paths()?)?;
    lease.before_effect()?;
    let bytes =
        serde_json::to_vec_pretty(file).map_err(|err| format!("Cannot serialize agents: {err}"))?;
    write_atomic(&agents_path()?, &bytes)
}

/// Seeds first (registry order), then user agents.
fn merged(file: &AgentsFile) -> Result<Vec<AgentRecord>, String> {
    let mut out = Vec::with_capacity(SEEDS.len() + file.agents.len());
    for seed in SEEDS {
        let base = seed_record(seed);
        let patch = file.overrides.get(seed.id).and_then(JsonValue::as_object);
        // One malformed override must not take the registry down with it: a
        // failed merge falls back to the seed for that agent alone. Propagating
        // would leave `agents_list` empty, which makes every feature-bound
        // builtin fail with `agent_not_found` and hides the very pane the user
        // would reset it from — with no way back except editing the file.
        out.push(match patch {
            Some(patch) if !patch.is_empty() => {
                apply_patch(&base, patch).unwrap_or_else(|_| seed_record(seed))
            }
            _ => base,
        });
    }
    let seed_ids: BTreeSet<&str> = SEEDS.iter().map(|seed| seed.id).collect();
    for agent in &file.agents {
        // A release that adds a seed id a user agent already uses would
        // otherwise list both, and the duplicate would be uneditable (upsert
        // routes to the builtin) and undeletable (delete refuses builtins).
        if seed_ids.contains(agent.id.as_str()) {
            continue;
        }
        let mut agent = agent.clone();
        agent.builtin = false;
        agent.customized = false;
        agent.recommended_schedule = None;
        out.push(agent);
    }
    Ok(out)
}

fn apply_patch(
    base: &AgentRecord,
    patch: &JsonMap<String, JsonValue>,
) -> Result<AgentRecord, String> {
    let mut value = serde_json::to_value(base)
        .map_err(|err| format!("Cannot serialize agent {}: {err}", base.id))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| format!("agent_serialize_failed: {}", base.id))?;
    for (key, patched) in patch {
        if !OVERRIDABLE_FIELDS.contains(&key.as_str()) {
            continue;
        }
        object.insert(key.clone(), patched.clone());
    }
    let mut merged: AgentRecord = serde_json::from_value(value)
        .map_err(|err| format!("agent_override_invalid: {} ({err})", base.id))?;
    merged.builtin = true;
    merged.customized = true;
    merged.recommended_schedule = base.recommended_schedule.clone();
    Ok(merged)
}

/// The sparse set of overridable fields where `next` differs from the seed.
fn diff_vs_seed(
    seed: &AgentRecord,
    next: &AgentRecord,
) -> Result<JsonMap<String, JsonValue>, String> {
    let seed_value = serde_json::to_value(seed)
        .map_err(|err| format!("Cannot serialize agent {}: {err}", seed.id))?;
    let next_value = serde_json::to_value(next)
        .map_err(|err| format!("Cannot serialize agent {}: {err}", next.id))?;
    let mut patch = JsonMap::new();
    for field in OVERRIDABLE_FIELDS {
        // A field absent from the serialized seed (skip_serializing_if) is null
        // there; comparing the two Options this way keeps "cleared back to the
        // seed value" collapsing the patch entry instead of storing null.
        let before = seed_value.get(*field).cloned().unwrap_or(JsonValue::Null);
        let after = next_value.get(*field).cloned().unwrap_or(JsonValue::Null);
        if before != after {
            patch.insert((*field).to_string(), after);
        }
    }
    Ok(patch)
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// `^[a-z0-9][a-z0-9-]{0,47}$` — safe as a filesystem segment and as a log key.
fn validate_agent_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 48
        && id
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(format!("agent_id_invalid: {id}"))
    }
}

/// A background agent's prompt is required only when nothing else supplies one.
/// Feature-bound builtins (inbox-triage, meeting-notes, …) are driven by a UI
/// surface that builds the prompt per run, so their stored prompt is empty by
/// design; a user agent has no such surface and must carry its own. An empty
/// prompt is therefore exactly what makes an agent non-standalone, which is
/// what `agent_can_run_standalone` reports to the pane.
fn validate_agent(agent: &AgentRecord, builtin: bool) -> Result<(), String> {
    validate_agent_id(&agent.id)?;
    if !RUNTIMES.contains(&agent.runtime.as_str()) {
        return Err(format!("agent_runtime_invalid: {}", agent.runtime));
    }
    if !PERMISSION_MODES.contains(&agent.permission_mode.as_str()) {
        return Err(format!(
            "agent_permission_mode_invalid: {}",
            agent.permission_mode
        ));
    }
    if !KINDS.contains(&agent.kind.as_str()) {
        return Err(format!("agent_kind_invalid: {}", agent.kind));
    }
    if agent.kind == "background" {
        if agent.skill_name.trim().is_empty() {
            return Err("agent_skill_required".to_string());
        }
        if !builtin && agent.prompt.trim().is_empty() {
            return Err("agent_prompt_required".to_string());
        }
    }
    Ok(())
}

/// True when the agent carries everything a standalone run needs. A background
/// agent with no prompt only runs from the feature that owns it, and a schedule
/// pointing at one would dispatch an empty prompt.
pub fn agent_can_run_standalone(agent: &AgentRecord) -> bool {
    agent.kind == "background" && !agent.prompt.trim().is_empty()
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

pub fn agents_list() -> Result<Vec<AgentRecord>, String> {
    merged(&load_file()?)
}

/// Creates or updates one agent. For a builtin this stores the sparse diff
/// against the seed; for a user agent it stores the whole record.
pub fn agents_upsert(agent: AgentRecord) -> Result<AgentRecord, String> {
    agents_transaction(|lease| agents_upsert_in_transaction(agent, lease))
}

fn agents_upsert_in_transaction(
    agent: AgentRecord,
    lease: &PathTransactionLease,
) -> Result<AgentRecord, String> {
    lease.ensure_covered(agents_mutation_paths()?)?;
    lease.before_effect()?;
    let mut file = load_file()?;
    if let Some(seed) = find_seed(&agent.id) {
        // A builtin's identity fields are the seed's, whatever the client sent.
        let base = seed_record(seed);
        let mut next = agent;
        next.skill_name = base.skill_name.clone();
        next.kind = base.kind.clone();
        next.label_key = base.label_key.clone();
        validate_agent(&next, true)?;
        let patch = diff_vs_seed(&base, &next)?;
        if patch.is_empty() {
            file.overrides.remove(&base.id);
        } else {
            file.overrides
                .insert(base.id.clone(), JsonValue::Object(patch));
        }
        save_file_in_transaction(&file, lease)?;
        return merged(&file)?
            .into_iter()
            .find(|record| record.id == base.id)
            .ok_or_else(|| format!("agent_not_found: {}", base.id));
    }

    let mut next = agent;
    next.builtin = false;
    next.customized = false;
    next.recommended_schedule = None;
    next.label_key = None;
    validate_agent(&next, false)?;
    if next
        .label
        .as_ref()
        .is_none_or(|label| label.trim().is_empty())
    {
        return Err("agent_label_required".to_string());
    }
    match file.agents.iter_mut().find(|record| record.id == next.id) {
        Some(existing) => *existing = next.clone(),
        None => file.agents.push(next.clone()),
    }
    save_file_in_transaction(&file, lease)?;
    Ok(next)
}

#[cfg(test)]
pub fn agents_delete(id: String) -> Result<Vec<AgentRecord>, String> {
    agents_transaction(|lease| agents_delete_in_transaction(id, lease))
}

#[cfg(test)]
fn agents_delete_in_transaction(
    id: String,
    lease: &PathTransactionLease,
) -> Result<Vec<AgentRecord>, String> {
    lease.ensure_covered(agents_mutation_paths()?)?;
    lease.before_effect()?;
    if find_seed(&id).is_some() {
        // ~10 builtin rows: `enabled: false` is the delete. Revisit with
        // tombstones only when the builtin list becomes clutter.
        return Err("agent_builtin_not_deletable".to_string());
    }
    let mut file = load_file()?;
    let before = file.agents.len();
    file.agents.retain(|record| record.id != id);
    if file.agents.len() == before {
        return Err(format!("agent_not_found: {id}"));
    }
    save_file_in_transaction(&file, lease)?;
    merged(&file)
}

/// Drops a builtin's override patch, restoring every seed default.
#[cfg(test)]
pub fn agents_reset(id: String) -> Result<AgentRecord, String> {
    agents_transaction(|lease| agents_reset_in_transaction(id, lease))
}

#[cfg(test)]
fn agents_reset_in_transaction(
    id: String,
    lease: &PathTransactionLease,
) -> Result<AgentRecord, String> {
    lease.ensure_covered(agents_mutation_paths()?)?;
    lease.before_effect()?;
    let seed = find_seed(&id).ok_or_else(|| format!("agent_not_builtin: {id}"))?;
    let mut file = load_file()?;
    file.overrides.remove(&id);
    save_file_in_transaction(&file, lease)?;
    Ok(seed_record(seed))
}

/// IPC owns values before offloading; synchronous Rust callers keep their API.
pub mod ipc {
    use super::*;

    #[tauri::command]
    pub async fn agents_list() -> Result<Vec<AgentRecord>, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            if let Ok(path) = super::agents_path() {
                PathTransactionLease::test_stage(&[path], "worker:agents_list");
            }
            super::agents_list()
        })
        .await
        .map_err(|err| format!("agents_list_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn agents_upsert(agent: AgentRecord) -> Result<AgentRecord, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            if let Ok(path) = super::agents_path() {
                PathTransactionLease::test_stage(&[path], "worker:agents_upsert");
            }
            let updated = super::agents_upsert(agent)?;
            if !updated.enabled {
                crate::jobs::agent_jobs::stop_jobs_for_agent(&updated.id)?;
            }
            Ok(updated)
        })
        .await
        .map_err(|err| format!("agents_upsert_task_failed: {err}"))?
    }
}

/// Effective record for `id`, or `None`. Used by the scheduler to resolve a
/// schedule's `agentId` at dispatch time.
pub fn get_agent(id: &str) -> Option<AgentRecord> {
    get_agent_checked(id).ok().flatten()
}

pub(crate) fn get_agent_checked(id: &str) -> Result<Option<AgentRecord>, String> {
    Ok(agents_list()?.into_iter().find(|record| record.id == id))
}

// ---------------------------------------------------------------------------
// Global AI settings
// ---------------------------------------------------------------------------

/// The user-global `ai` block of `~/.maru/settings.json`.
///
/// The scheduler needs this because a timed dispatch has no frontend to read
/// settings from. Without it every scheduled run resolves its CLI through PATH
/// and runs at permission mode `plan`, so a runtime installed outside PATH
/// fails on a schedule while the same agent succeeds from the UI.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GlobalAiSettings {
    pub default_runtime: Option<String>,
    pub permission_mode: Option<String>,
    pub command_overrides: BTreeMap<String, String>,
}

impl GlobalAiSettings {
    pub fn command_override_for(&self, runtime: &str) -> Option<String> {
        self.command_overrides.get(runtime).cloned()
    }
}

pub fn global_ai_settings() -> GlobalAiSettings {
    read_global_ai_block()
        .map(parse_ai_block)
        .unwrap_or_default()
}

pub(crate) fn read_global_ai_block() -> Option<JsonValue> {
    let path = maru_home().ok()?.join("settings.json");
    let raw = fs::read_to_string(path).ok()?;
    let value: JsonValue = serde_json::from_str(&raw).ok()?;
    value.get("ai").cloned()
}

fn parse_ai_block(ai: JsonValue) -> GlobalAiSettings {
    let non_empty = |value: Option<&JsonValue>| {
        value
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let mut command_overrides = BTreeMap::new();
    if let Some(map) = ai.get("commandOverrides").and_then(JsonValue::as_object) {
        for (runtime, value) in map {
            if let Some(path) = non_empty(Some(value)) {
                command_overrides.insert(runtime.clone(), path);
            }
        }
    }
    GlobalAiSettings {
        default_runtime: non_empty(ai.get("defaultRuntime")),
        permission_mode: non_empty(ai.get("permissionMode")),
        command_overrides,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill_host::fs::test_home_for_bundle_tests;

    fn user_agent(id: &str) -> AgentRecord {
        AgentRecord {
            id: id.to_string(),
            label_key: None,
            label: Some("문서 변환".to_string()),
            description: None,
            skill_name: "md2docx".to_string(),
            runtime: "kimi".to_string(),
            permission_mode: "inherit".to_string(),
            prompt: "최근 보고서를 docx 로 변환".to_string(),
            kind: "background".to_string(),
            enabled: true,
            builtin: false,
            customized: false,
            recommended_schedule: None,
        }
    }

    #[test]
    fn seeds_are_valid_and_uniquely_named() {
        let mut ids: Vec<&str> = SEEDS.iter().map(|seed| seed.id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "duplicate seed id");
        for seed in SEEDS {
            let record = seed_record(seed);
            validate_agent(&record, true).unwrap_or_else(|err| {
                panic!("seed {} is invalid: {err}", seed.id);
            });
            // A seed that ships a recommended schedule must be runnable on its
            // own, or accepting that recommendation would dispatch an empty
            // prompt. Feature-bound seeds recommend nothing on purpose.
            assert!(
                seed.schedule.is_none() || agent_can_run_standalone(&record),
                "seed {} recommends a schedule but cannot run standalone",
                seed.id
            );
        }
    }

    #[test]
    fn override_patch_is_sparse_and_survives_a_seed_change() {
        let _home = test_home_for_bundle_tests();
        let base = seed_record(find_seed("inbox-triage").unwrap());

        let mut edited = base.clone();
        edited.runtime = "codex".to_string();
        agents_upsert(edited).unwrap();

        // Only the changed field is persisted, so every untouched field keeps
        // tracking the seed across an upgrade.
        let file = load_file().unwrap();
        let patch = file.overrides.get("inbox-triage").unwrap();
        assert_eq!(patch.as_object().unwrap().len(), 1);
        assert_eq!(patch["runtime"], JsonValue::from("codex"));

        // Simulate a seed whose prompt changed in a release: the merge reads
        // the new seed value for the untouched field.
        let mut next_seed = base.clone();
        next_seed.prompt = "새 시드 프롬프트".to_string();
        let merged_after_upgrade = apply_patch(&next_seed, patch.as_object().unwrap()).unwrap();
        assert_eq!(merged_after_upgrade.runtime, "codex");
        assert_eq!(merged_after_upgrade.prompt, "새 시드 프롬프트");
        assert!(merged_after_upgrade.customized);
    }

    #[test]
    fn editing_a_builtin_back_to_the_seed_value_drops_the_patch() {
        let _home = test_home_for_bundle_tests();
        let base = seed_record(find_seed("inbox-triage").unwrap());

        let mut edited = base.clone();
        edited.runtime = "kiro".to_string();
        agents_upsert(edited).unwrap();
        assert!(load_file().unwrap().overrides.contains_key("inbox-triage"));

        agents_upsert(base).unwrap();
        assert!(!load_file().unwrap().overrides.contains_key("inbox-triage"));
    }

    #[test]
    fn reset_restores_the_seed() {
        let _home = test_home_for_bundle_tests();
        let mut edited = seed_record(find_seed("task-extract").unwrap());
        edited.enabled = false;
        edited.runtime = "codex".to_string();
        agents_upsert(edited).unwrap();

        let restored = agents_reset("task-extract".to_string()).unwrap();
        assert!(restored.enabled);
        assert_eq!(restored.runtime, "inherit");
        assert!(load_file().unwrap().overrides.is_empty());
    }

    #[test]
    fn a_builtin_cannot_be_repointed_at_another_skill_or_deleted() {
        let _home = test_home_for_bundle_tests();
        let mut edited = seed_record(find_seed("meeting-notes").unwrap());
        edited.skill_name = "git-sync".to_string();
        let saved = agents_upsert(edited).unwrap();
        assert_eq!(saved.skill_name, "meeting-notes");

        assert_eq!(
            agents_delete("meeting-notes".to_string()).unwrap_err(),
            "agent_builtin_not_deletable"
        );
    }

    #[test]
    fn user_agents_round_trip_and_validate() {
        let _home = test_home_for_bundle_tests();
        assert_eq!(
            agents_upsert(user_agent("Bad Id")).unwrap_err(),
            "agent_id_invalid: Bad Id"
        );

        let mut missing_prompt = user_agent("doc-convert");
        missing_prompt.prompt = "  ".to_string();
        assert_eq!(
            agents_upsert(missing_prompt).unwrap_err(),
            "agent_prompt_required"
        );

        agents_upsert(user_agent("doc-convert")).unwrap();
        let listed = agents_list().unwrap();
        assert_eq!(listed.len(), SEEDS.len() + 1);
        let created = listed.iter().find(|a| a.id == "doc-convert").unwrap();
        assert!(!created.builtin);
        assert_eq!(created.runtime, "kimi");

        // Upsert is idempotent on id, not append-only.
        agents_upsert(user_agent("doc-convert")).unwrap();
        assert_eq!(agents_list().unwrap().len(), SEEDS.len() + 1);

        agents_delete("doc-convert".to_string()).unwrap();
        assert_eq!(agents_list().unwrap().len(), SEEDS.len());
        assert_eq!(
            agents_delete("doc-convert".to_string()).unwrap_err(),
            "agent_not_found: doc-convert"
        );
    }

    #[test]
    fn a_user_agent_cannot_shadow_a_builtin_id() {
        let _home = test_home_for_bundle_tests();
        // Upserting a seed id always lands on the builtin override path, so a
        // second record with that id can never exist in `agents`.
        let mut shadow = user_agent("task-extract");
        shadow.runtime = "codex".to_string();
        agents_upsert(shadow).unwrap();

        assert!(load_file().unwrap().agents.is_empty());
        let listed = agents_list().unwrap();
        assert_eq!(listed.iter().filter(|a| a.id == "task-extract").count(), 1);
        assert!(
            listed
                .iter()
                .find(|a| a.id == "task-extract")
                .unwrap()
                .builtin
        );
    }

    #[test]
    fn global_ai_settings_reads_overrides_and_skips_blanks() {
        let parsed = parse_ai_block(serde_json::json!({
            "defaultRuntime": "claude",
            "permissionMode": "bypassPermissions",
            "commandOverrides": { "claude": null, "kimi": "/opt/kimi", "kiro": "  " },
        }));
        assert_eq!(parsed.default_runtime.as_deref(), Some("claude"));
        assert_eq!(parsed.permission_mode.as_deref(), Some("bypassPermissions"));
        assert_eq!(
            parsed.command_override_for("kimi").as_deref(),
            Some("/opt/kimi")
        );
        assert!(parsed.command_override_for("claude").is_none());
        assert!(parsed.command_override_for("kiro").is_none());

        // A missing file must degrade to defaults, never fail a dispatch.
        let _home = test_home_for_bundle_tests();
        assert_eq!(global_ai_settings(), GlobalAiSettings::default());
    }

    #[test]
    fn get_agent_reads_the_merged_record() {
        let _home = test_home_for_bundle_tests();
        let mut edited = seed_record(find_seed("task-extract").unwrap());
        edited.runtime = "kimi".to_string();
        agents_upsert(edited).unwrap();

        assert_eq!(get_agent("task-extract").unwrap().runtime, "kimi");
        assert!(get_agent("nope").is_none());
    }

    #[test]
    fn a_malformed_override_degrades_to_the_seed_instead_of_emptying_the_registry() {
        let _home = test_home_for_bundle_tests();
        // Hand-edited or written by an older release with a different type.
        let mut file = AgentsFile::default();
        file.overrides.insert(
            "task-extract".to_string(),
            serde_json::json!({ "enabled": "yes" }),
        );
        save_file(&file).unwrap();

        // Propagating would leave agents_list empty, which makes every
        // feature-bound builtin fail with agent_not_found and hides the pane
        // the user would reset it from.
        let listed = agents_list().unwrap();
        assert_eq!(listed.len(), SEEDS.len());
        let extract = listed.iter().find(|a| a.id == "task-extract").unwrap();
        assert!(extract.enabled);
        assert!(listed.iter().any(|a| a.id == "inbox-triage"));
    }

    #[test]
    fn a_seed_id_added_later_never_lists_twice() {
        let _home = test_home_for_bundle_tests();
        // A user agent created before a release introduced the same seed id
        // would otherwise be listed twice, uneditable (upsert routes to the
        // builtin) and undeletable (delete refuses builtins).
        let mut file = AgentsFile::default();
        let mut squatter = user_agent("task-extract");
        squatter.label = Some("내 동기화".to_string());
        file.agents.push(squatter);
        save_file(&file).unwrap();

        let listed = agents_list().unwrap();
        assert_eq!(listed.iter().filter(|a| a.id == "task-extract").count(), 1);
        assert!(
            listed
                .iter()
                .find(|a| a.id == "task-extract")
                .unwrap()
                .builtin
        );
    }

    #[test]
    fn an_override_for_a_removed_seed_loads_and_stays_in_the_file() {
        let _home = test_home_for_bundle_tests();
        // maru#691 removed the vault-hygiene, vault-proposal, daily-digest and
        // git-sync seeds. A user who customized one keeps that override on disk.
        let mut file = AgentsFile::default();
        for id in [
            "vault-hygiene",
            "vault-proposal",
            "daily-digest",
            "git-sync",
        ] {
            file.overrides.insert(
                id.to_string(),
                serde_json::json!({ "enabled": true, "runtime": "codex" }),
            );
        }
        save_file(&file).unwrap();

        let listed = agents_list().unwrap();
        assert_eq!(listed.len(), SEEDS.len());
        assert!(!listed
            .iter()
            .any(|a| a.id == "git-sync" || a.id == "vault-hygiene"));
        assert!(get_agent("git-sync").is_none());

        let mut edited = seed_record(find_seed("task-extract").unwrap());
        edited.runtime = "kimi".to_string();
        agents_upsert(edited).unwrap();
        let overrides = load_file().unwrap().overrides;
        for id in [
            "vault-hygiene",
            "vault-proposal",
            "daily-digest",
            "git-sync",
        ] {
            assert!(overrides.contains_key(id), "override {id} was dropped");
        }
        assert!(overrides.contains_key("task-extract"));
    }
}

#[cfg(test)]
mod phase08_16 {
    use super::*;
    use crate::atomic_file::phase08_06::{boundary, run, Held, Home};
    use crate::atomic_file::PathTransactionTestHook;
    use crate::workspace_files::{ipc as files_ipc, phase08_06::TrashFixture};
    use std::sync::mpsc;
    use std::time::Duration;

    fn text(path: &std::path::Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn agents_file(home: &std::path::Path) -> std::path::PathBuf {
        home.join(".maru/agents.json")
    }

    fn start<F>(future: F) -> mpsc::Receiver<F::Output>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let (tx, rx) = mpsc::channel();
        tauri::async_runtime::spawn(async move {
            let _ = tx.send(future.await);
        });
        rx
    }

    fn done<T>(rx: mpsc::Receiver<T>) -> T {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("agents fixture completion")
    }

    fn user_agent(id: &str) -> AgentRecord {
        AgentRecord {
            id: id.to_string(),
            label_key: None,
            label: Some("문서 변환".to_string()),
            description: None,
            skill_name: "md2docx".to_string(),
            runtime: "kimi".to_string(),
            permission_mode: "inherit".to_string(),
            prompt: "최근 보고서를 docx 로 변환".to_string(),
            kind: "background".to_string(),
            enabled: true,
            builtin: false,
            customized: false,
            recommended_schedule: None,
        }
    }

    #[test]
    fn phase08_16_agents_list_and_upsert_wrappers_round_trip() {
        let home = Home::new();
        let listed = run(ipc::agents_list()).unwrap();
        assert_eq!(listed.len(), SEEDS.len());
        assert!(listed.iter().any(|a| a.id == "inbox-triage"));

        let saved = run(ipc::agents_upsert(user_agent("doc-convert"))).unwrap();
        assert_eq!(saved.id, "doc-convert");
        assert!(!saved.builtin);
        assert_eq!(run(ipc::agents_list()).unwrap().len(), SEEDS.len() + 1);

        let mut edited = seed_record(find_seed("task-extract").unwrap());
        edited.runtime = "codex".to_string();
        let patched = run(ipc::agents_upsert(edited)).unwrap();
        assert!(patched.builtin);
        assert_eq!(patched.runtime, "codex");
        assert!(load_file().unwrap().overrides.contains_key("task-extract"));

        let mut bad_id = user_agent("Bad Id");
        bad_id.runtime = "claude".to_string();
        assert_eq!(
            run(ipc::agents_upsert(bad_id)).unwrap_err(),
            "agent_id_invalid: Bad Id"
        );
        let mut no_label = user_agent("no-label");
        no_label.label = Some("   ".to_string());
        assert_eq!(
            run(ipc::agents_upsert(no_label)).unwrap_err(),
            "agent_label_required"
        );
        assert!(agents_file(home.root.path()).is_file());
    }

    #[test]
    fn phase08_16_agents_list_and_upsert_wrappers_yield_same_poll_and_map_join_failure() {
        let home = Home::new();
        let file = agents_file(home.root.path());
        boundary(file.clone(), "agents_list", ipc::agents_list());
        boundary(
            file.clone(),
            "agents_upsert",
            ipc::agents_upsert(user_agent("doc-convert")),
        );
        run(ipc::agents_upsert(user_agent("doc-convert"))).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn phase08_16_agents_files_parent_both_orders_and_aliases_no_recreation() {
        let home = Home::new();
        let root = home.root.path();
        for parent in ["rename", "trash"] {
            for parent_first in [false, true] {
                for alias in [false, true] {
                    if alias && parent == "trash" {
                        continue;
                    }
                    let fixture = tempfile::tempdir_in(root).unwrap();
                    let fixture_root = fixture.path();
                    std::env::set_var("MARU_TEST_HOME", fixture_root);
                    let maru_dir = fixture_root.join(".maru");
                    fs::create_dir_all(&maru_dir).unwrap();
                    let external = fixture_root.join("external");
                    fs::create_dir(&external).unwrap();
                    let (selected, key) = if alias {
                        fs::remove_dir(&maru_dir).unwrap();
                        std::os::unix::fs::symlink(&external, &maru_dir).unwrap();
                        (external.clone(), maru_dir.join("agents.json"))
                    } else {
                        (maru_dir.clone(), maru_dir.join("agents.json"))
                    };
                    let vault = text(fixture_root);
                    let trash_target = fixture_root.join("trash-target");
                    let agent = user_agent("doc-convert");
                    let selected_for_parent = selected.clone();
                    let trash_target_for_parent = trash_target.clone();
                    let parent_future = async move {
                        if parent == "rename" {
                            files_ipc::rename_workspace_entry(
                                vault,
                                text(&selected_for_parent),
                                "moved".into(),
                            )
                            .await
                            .map(|outcome| assert!(outcome.error.is_none()))
                        } else {
                            let _trash = TrashFixture::new(
                                selected_for_parent.clone(),
                                trash_target_for_parent.clone(),
                            );
                            files_ipc::trash_workspace_entries(
                                vault,
                                vec![text(&selected_for_parent)],
                            )
                            .await
                            .map(|outcomes| assert!(outcomes[0].error.is_none()))
                        }
                    };
                    let child_future = ipc::agents_upsert(agent);
                    if parent_first {
                        let held = Held::new(selected.clone(), "pre-effect");
                        let p = start(parent_future);
                        held.wait();
                        let waiting = Held::new(key.clone(), "before-admission");
                        let c = start(child_future);
                        waiting.wait();
                        waiting.release();
                        assert!(c.recv_timeout(Duration::from_millis(20)).is_err());
                        held.release();
                        done(p).unwrap();
                        assert!(
                            done(c).is_err(),
                            "{parent}/{alias}: renamed original parent must fail revalidation"
                        );
                    } else {
                        let held = Held::new(key.clone(), "pre-effect");
                        let c = start(child_future);
                        held.wait();
                        let waiting = Held::new(selected.clone(), "before-admission");
                        let p = start(parent_future);
                        waiting.wait();
                        waiting.release();
                        assert!(p.recv_timeout(Duration::from_millis(20)).is_err());
                        held.release();
                        done(c).unwrap();
                        done(p).unwrap();
                        let moved = if parent == "rename" {
                            fixture_root.join("moved")
                        } else {
                            trash_target.clone()
                        };
                        assert!(moved.join("agents.json").is_file(), "{parent}/{alias}");
                    }
                    assert!(
                        !selected.exists(),
                        "{parent}/{alias}: original agent parent recreated"
                    );
                }
            }
        }
    }

    #[test]
    fn phase08_16_agents_error_and_unwind_release_admission() {
        let home = Home::new();
        let root = home.root.path();
        let file = agents_file(root);
        fs::create_dir_all(root.join(".maru")).unwrap();

        // An unwinding worker releases the whole admitted set.
        {
            let _panic = PathTransactionTestHook::new(file, "pre-effect", || {
                panic!("fixture agents transaction unwind")
            });
            assert!(run(ipc::agents_upsert(user_agent("doc-convert")))
                .unwrap_err()
                .starts_with("agents_upsert_task_failed:"));
        }
        let saved = run(ipc::agents_upsert(user_agent("doc-convert"))).unwrap();
        assert_eq!(saved.id, "doc-convert");
    }
}
