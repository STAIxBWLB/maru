//! Workspace job records for saved agents and migrated schedules.

use super::*;
use crate::approval::{require_approval, ApprovalState};
use crate::vault_list::{assert_document_write_readonly, WorkspaceWriteAction};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentJobSchedule {
    pub(super) agent_id: String,
    pub(super) hour: u32,
    pub(super) minute: u32,
    #[serde(default)]
    pub(super) days_of_week: Vec<u32>,
}

fn maru_program(verb: &str, id: &str, work: &Path) -> Result<JobProgram, String> {
    let exe = std::env::current_exe().map_err(|error| {
        format!(
            "agent_job_executable_unavailable: {error}; reopen Maru from its installed location"
        )
    })?;
    let exe = stable_invoked_executable(&exe, std::env::args_os().next().as_deref());
    Ok(JobProgram {
        command: exe.to_string_lossy().into_owned(),
        args: vec![
            "--maru-cli".into(),
            "agent".into(),
            verb.into(),
            id.into(),
            "--work".into(),
            work.to_string_lossy().into_owned(),
        ],
        env: BTreeMap::new(),
    })
}

pub(super) fn validate_calendar(hour: u32, minute: u32, days: &[u32]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    if hour > 23 || minute > 59 || days.iter().any(|day| *day > 6 || !seen.insert(day)) {
        return Err(
            "job_schedule_invalid: choose a valid time and unique weekdays from 0 to 6".into(),
        );
    }
    Ok(())
}

fn schedule(hour: u32, minute: u32, days_of_week: Vec<u32>) -> JobSchedule {
    JobSchedule {
        hour,
        minute,
        days_of_week,
        recovery_interval_seconds: 3600,
        recovery_mode: RecoveryMode::MissedFire,
        run_at_load: false,
    }
}

fn log_dir(id: &str) -> JobLogs {
    JobLogs {
        dir: format!(".maru/jobs-state/logs/{id}"),
    }
}

pub(crate) fn migrated_record(
    work: &Path,
    legacy: &crate::scheduler::LegacySchedule,
) -> Result<JobRecord, String> {
    let id = format!("schedule-{}", legacy.id);
    validate_job_id(&id)?;
    validate_calendar(legacy.hour, legacy.minute, &legacy.days_of_week)?;
    Ok(JobRecord {
        title: legacy.name.clone(),
        description: String::new(),
        program: maru_program("run-legacy-schedule", &legacy.id, work)?,
        schedule: schedule(legacy.hour, legacy.minute, legacy.days_of_week.clone()),
        logs: log_dir(&id),
        enabled: legacy.enabled,
        agent_id: legacy.agent_id.clone(),
        legacy_schedule_id: Some(legacy.id.clone()),
        id,
    })
}

fn reject_link(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("job_record_path_invalid: a schedule path is a symlink; inspect the workspace .maru directory".into());
    }
    Ok(())
}

fn save_records(work: &Path, jobs: &JobsFile, lease: &PathTransactionLease) -> Result<(), String> {
    let path = jobs_file_path(work);
    lease.ensure_covered([path.clone()])?;
    lease.before_effect()?;
    reject_link(&work.join(".maru"))?;
    reject_link(&path)?;
    assert_document_write_readonly(
        &work.to_string_lossy(),
        &path,
        if path.exists() {
            WorkspaceWriteAction::Modify
        } else {
            WorkspaceWriteAction::Create
        },
    )?;
    let mut json = serde_json::to_vec_pretty(jobs)
        .map_err(|error| format!("jobs_encode_failed: {error}; inspect .maru/jobs.json"))?;
    json.push(b'\n');
    crate::atomic_file::write_atomic(&path, &json)
        .map_err(|error| format!("jobs_write_failed: {error}; check .maru/jobs.json permissions"))
}

pub(crate) fn add_agent_job(
    approvals: &ApprovalState,
    work_path: &str,
    input: AgentJobSchedule,
    approval_id: Option<String>,
) -> Result<JobStatus, String> {
    // Reject before even creating parent directories or resolving a provider.
    require_approval(approvals, approval_id, "scheduler.add")?;
    if !cfg!(any(target_os = "macos", test)) {
        return Err(
            "jobs_platform_unsupported: scheduled runs require macOS; run the automation manually"
                .into(),
        );
    }
    validate_calendar(input.hour, input.minute, &input.days_of_week)?;
    let work = crate::vault::normalize_existing_dir(work_path).map_err(|error| {
        format!("job_workspace_invalid: {error}; reopen the workspace and retry")
    })?;
    let agent = crate::skill_host::dispatch::standalone_agent(&input.agent_id)?;
    crate::skill_resolver::resolve_skill(&agent.skill_name)?;
    let id = format!("agent-{}", uuid::Uuid::new_v4().simple());
    let record = JobRecord {
        logs: log_dir(&id),
        title: agent.label.unwrap_or_else(|| agent.id.clone()),
        description: String::new(),
        program: maru_program("run", &agent.id, &work)?,
        schedule: schedule(input.hour, input.minute, input.days_of_week),
        enabled: true,
        agent_id: Some(agent.id),
        legacy_schedule_id: None,
        id: id.clone(),
    };
    let request = PathTransactionRequest::new([work.join(".maru"), jobs_file_path(&work)])?
        .require_parent(&work)?;
    with_path_transactions(request, |lease| {
        lease.before_effect()?;
        reject_link(&work.join(".maru"))?;
        reject_link(&jobs_file_path(&work))?;
        let _guard = jobs_guard()?;
        let mut jobs = load_jobs(&work)?;
        jobs.schema = JOBS_SCHEMA;
        jobs.jobs.push(record);
        save_records(&work, &jobs, lease)
    })?;
    install_agent_job(&work, &id).map_err(|error| {
        format!("agent_job_install_failed: {error}; the job was saved, retry Install in Jobs")
    })
}

pub(crate) fn install_agent_job(work: &Path, id: &str) -> Result<JobStatus, String> {
    let directory = launch_agents_dir()?;
    let parent = directory
        .parent()
        .ok_or("LaunchAgents parent missing; check the home directory")?;
    let request = PathTransactionRequest::new([directory.clone()])?;
    with_path_transactions(request, |lease| {
        lease.before_effect()?;
        reject_link(parent)?;
        reject_link(&directory)?;
        fs::create_dir_all(&directory).map_err(|error| {
            format!(
                "launch_agents_create_failed: {error}; check ~/Library/LaunchAgents permissions"
            )
        })
    })?;
    jobs_install_in(work, id)
}

pub(crate) fn migrate_records(
    work: &Path,
    source: &Path,
    archive: &Path,
) -> Result<Vec<JobRecord>, String> {
    let request = PathTransactionRequest::new([
        work.join(".maru"),
        jobs_file_path(work),
        source.to_path_buf(),
        archive.to_path_buf(),
    ])?
    .require_parent(work)?;
    with_path_transactions(request, |lease| {
        lease.before_effect()?;
        for path in [&work.join(".maru"), &jobs_file_path(work), source, archive] {
            reject_link(path)?;
        }
        if !source.exists() {
            return Ok(Vec::new());
        }
        if archive.exists() {
            return Err("schedule_archive_exists: both schedules.json and schedules.json.migrated exist; inspect the two files before retrying".into());
        }
        assert_document_write_readonly(
            &work.to_string_lossy(),
            source,
            WorkspaceWriteAction::RenameMove,
        )?;
        let schedules = crate::scheduler::read_legacy_schedules(source)?;
        let mut records = schedules
            .iter()
            .map(|schedule| migrated_record(work, schedule))
            .collect::<Result<Vec<_>, _>>()?;
        let _guard = jobs_guard()?;
        let mut jobs = load_jobs(work)?;
        for record in &records {
            if let Some(existing) = jobs.jobs.iter().find(|job| job.id == record.id) {
                if existing != record {
                    return Err(format!(
                        "schedule_job_conflict: {}; inspect .maru/jobs.json before retrying",
                        record.id
                    ));
                }
            } else {
                jobs.jobs.push(record.clone());
            }
        }
        jobs.schema = JOBS_SCHEMA;
        save_records(work, &jobs, lease)?;
        fs::rename(source, archive).map_err(|error| {
            format!("schedule_archive_failed: {error}; check .maru permissions and restart Maru")
        })?;
        // Only enabled jobs are candidates for native installation.
        records.retain(|job| job.enabled);
        Ok(records)
    })
}

pub(crate) fn stop_jobs_for_agent(agent_id: &str) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Ok(());
    }
    let registry = crate::vault_list::load_registry()?;
    let mut errors = Vec::new();
    for workspace in registry.workspaces {
        let work = Path::new(&workspace.path);
        if !jobs_file_path(work).is_file() {
            continue;
        }
        match load_jobs(work) {
            Ok(jobs) => {
                for job in jobs
                    .jobs
                    .iter()
                    .filter(|job| job.agent_id.as_deref() == Some(agent_id))
                {
                    let result = status_for(job, work).and_then(|status| {
                        if status.installed {
                            jobs_stop_in(work, &job.id).map(|_| ())
                        } else {
                            Ok(())
                        }
                    });
                    if let Err(error) = result {
                        errors.push(error);
                    }
                }
            }
            Err(error) => errors.push(error),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "agent_jobs_stop_failed: {}; the agent is disabled; inspect its jobs in Settings",
            errors.join("; ")
        ))
    }
}
