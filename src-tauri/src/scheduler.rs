//! One-time migration from app schedules to workspace launchd jobs.

use std::fs;
use std::io::Read;
use std::path::Path;

use serde::Deserialize;

use crate::agents::{agent_can_run_standalone, get_agent, AgentRecord};

const MAX_LEGACY_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LegacySchedule {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) skill_id: String,
    runtime: String,
    prompt: String,
    pub(crate) hour: u32,
    pub(crate) minute: u32,
    #[serde(default)]
    pub(crate) days_of_week: Vec<u32>,
    pub(crate) enabled: bool,
    pub(crate) agent_id: Option<String>,
}

pub(crate) fn read_legacy_schedules(path: &Path) -> Result<Vec<LegacySchedule>, String> {
    let read_error = |error| {
        format!(
            "schedule_read_failed: {error}; inspect .maru/schedules.json and its migration archive"
        )
    };
    if !fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
    {
        return Err("schedule_source_invalid: expected a regular schedule file; inspect .maru/schedules.json.migrated".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(read_error)?
        .take(MAX_LEGACY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    if bytes.len() as u64 > MAX_LEGACY_BYTES {
        return Err("schedule_source_too_large: schedule file exceeds 4 MiB; inspect it before retrying migration".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    let schedules: Vec<LegacySchedule> = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "schedule_parse_failed: {error}; repair the schedule file before retrying migration"
        )
    })?;
    if schedules
        .iter()
        .any(|schedule| schedule.id.is_empty() || !seen.insert(&schedule.id))
    {
        return Err("schedule_id_invalid: a legacy schedule id is empty or repeated; repair schedules.json before restarting".into());
    }
    Ok(schedules)
}

fn migrate_workspace(work: &Path) -> Result<(), String> {
    let root = work.join(".maru");
    let source = root.join("schedules.json");
    if !source.exists() {
        return Ok(());
    }
    let records = crate::jobs::agent_jobs::migrate_records(
        work,
        &source,
        &root.join("schedules.json.migrated"),
    )?;
    if cfg!(target_os = "macos") {
        for record in records {
            if record
                .agent_id
                .as_deref()
                .and_then(get_agent)
                .is_some_and(|agent| !agent.enabled)
            {
                continue;
            }
            if let Err(error) = crate::jobs::agent_jobs::install_agent_job(work, &record.id) {
                eprintln!(
                    "maru: migrated job {} could not install: {error}; retry Install in Jobs",
                    record.id
                );
            }
        }
    }
    Ok(())
}

fn installed_release() -> bool {
    if cfg!(debug_assertions) {
        return false;
    }
    if !cfg!(target_os = "macos") {
        return true;
    }
    std::env::current_exe()
        .ok()
        .as_deref()
        .is_some_and(is_macos_bundle_executable)
}

fn is_macos_bundle_executable(exe: &Path) -> bool {
    let Some(macos) = exe.parent() else {
        return false;
    };
    let Some(contents) = macos.parent() else {
        return false;
    };
    macos.ends_with("MacOS")
        && contents.ends_with("Contents")
        && contents
            .parent()
            .is_some_and(|bundle| bundle.extension().is_some_and(|ext| ext == "app"))
}

pub(crate) fn migrate_workspace_schedules() {
    if !installed_release() {
        eprintln!("maru: schedule migration skipped because this executable is outside an installed release build; open the installed Maru app to migrate");
        return;
    }
    match crate::vault_list::load_registry() {
        Ok(registry) => {
            for workspace in registry.workspaces {
                if let Err(error) = migrate_workspace(Path::new(&workspace.path)) {
                    eprintln!("maru: schedule migration failed: {error}");
                }
            }
        }
        Err(error) => {
            eprintln!("maru: schedule migration could not read workspaces: {error}; reopen Maru")
        }
    }
}

pub(crate) fn run_legacy_schedule(id: &str, work_path: &str) -> Result<i32, String> {
    let work = crate::vault::normalize_existing_dir(work_path)?;
    let path = work.join(".maru/schedules.json.migrated");
    let schedule = read_legacy_schedules(&path)?
        .into_iter()
        .find(|schedule| schedule.id == id)
        .ok_or_else(|| {
            format!("schedule_not_found: {id}; inspect the migrated schedule archive")
        })?;
    if std::env::var("MARU_SCHEDULED_JOB_ID").as_deref() != Ok(format!("schedule-{id}").as_str()) {
        return Err("legacy_schedule_requires_job: run this archived schedule through Jobs".into());
    }
    let agent = schedule
        .agent_id
        .as_deref()
        .map(crate::agents::get_agent_checked)
        .transpose()
        .map_err(|error| {
            format!("agent_registry_failed: {error}; inspect or repair ~/.maru/agents.json")
        })?
        .flatten();
    if let Some(agent) = &agent {
        if !agent.enabled {
            return Err(format!(
                "agent_disabled: {}; enable it in Office AI & Automation",
                agent.id
            ));
        }
    }
    let agent = agent
        .filter(agent_can_run_standalone)
        .unwrap_or_else(|| AgentRecord {
            id: schedule.id,
            label: Some(schedule.name),
            label_key: None,
            description: None,
            skill_name: schedule.skill_id,
            runtime: schedule.runtime.clone(),
            permission_mode: "plan".into(),
            prompt: schedule.prompt,
            kind: "background".into(),
            enabled: true,
            builtin: false,
            customized: false,
            recommended_schedule: None,
        });
    crate::skill_host::dispatch::run_headless_agent(
        agent,
        schedule.agent_id.as_deref(),
        work_path,
        Some(&schedule.runtime),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_startup_requires_a_release_and_macos_bundle() {
        if cfg!(debug_assertions) {
            assert!(!installed_release());
        }
        assert!(is_macos_bundle_executable(Path::new(
            "/Applications/Maru.app/Contents/MacOS/maru"
        )));
        assert!(!is_macos_bundle_executable(Path::new(
            "/work/target/release/maru"
        )));
        assert!(!is_macos_bundle_executable(Path::new(
            "/work/Maru/Contents/MacOS/maru"
        )));
    }

    #[test]
    fn migrates_legacy_calendars_and_leaves_disabled_jobs_uninstalled() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = tempfile::tempdir().unwrap();
        let work = work.path().canonicalize().unwrap();
        let root = work.join(".maru");
        fs::create_dir(&root).unwrap();
        let source = root.join("schedules.json");
        let raw = br#"[{"id":"one","name":"Weekly","skillId":"vault-lint","runtime":"codex","prompt":"Check","hour":9,"minute":15,"daysOfWeek":[0,3],"enabled":false}]"#;
        fs::write(&source, raw).unwrap();
        // Exercise the migration worker explicitly in an isolated workspace.
        migrate_workspace(&work).unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read(root.join("schedules.json.migrated")).unwrap(), raw);
        let before = fs::read(root.join("jobs.json")).unwrap();
        let jobs = crate::jobs::load_jobs(&work).unwrap();
        assert_eq!(jobs.jobs.len(), 1);
        let job = &jobs.jobs[0];
        assert_eq!(job.legacy_schedule_id.as_deref(), Some("one"));
        assert_eq!((job.schedule.hour, job.schedule.minute), (9, 15));
        assert_eq!(job.schedule.days_of_week, [0, 3]);
        assert!(!job.enabled);
        migrate_workspace(&work).unwrap();
        assert_eq!(fs::read(root.join("jobs.json")).unwrap(), before);
    }
}
