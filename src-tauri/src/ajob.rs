//! Read-only view of the jobs that `ajob` runs, for the review queue.
//! Every answer comes from `ajob jobs`; nothing under `.ajob/` is opened.
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::command_output::{
    run_command_with_timeout_and_limits, CommandTermination, OutputLimits,
};
use crate::skill_host::fs::install_root_base;
use crate::vault::normalize_existing_dir;
use crate::{family_tools, site_launcher};

// The queue shows one fixed line per code. Tool output and paths stay out.
const MISSING: &str = "ajob_missing: run `asuite install ajob`, then refresh the review queue";
const TOO_OLD: &str =
    "ajob_too_old: update ajob, with `asuite update ajob` or the way it was installed, then refresh the review queue";
const FAILED: &str =
    "ajob_failed: run `ajob --workspace . doctor` in this workspace, with the --live and --scheduler options of the installation, then refresh the review queue";

/// `ajob jobs` waits up to 2 seconds for the workspace and then asks the
/// scheduler once per job, so this leaves room for a slow answer and still ends
/// before the queue asks again after 30 seconds.
const TIMEOUT: Duration = Duration::from_secs(10);
/// One job takes about 250 bytes, so this holds about 4000 jobs.
const REPORT_LIMIT: usize = 1024 * 1024;

#[derive(Debug, Deserialize)]
struct Report {
    api: u32,
    jobs: Vec<ReportedJob>,
}

#[derive(Debug, Deserialize)]
struct ReportedJob {
    id: String,
    inventory: Inventory,
    // The keys of this report are required. A missing one here must not read
    // as a success.
    #[serde(deserialize_with = "Option::deserialize")]
    failure: Option<AjobFailure>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Inventory {
    Aligned,
    Drift,
    Unregistered,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct AjobJobList {
    jobs: Vec<AjobJob>,
    /// Set when the console has an `ajob` panel that shows this workspace. The
    /// SHA-256 of the workspace path goes into the link: a console that still
    /// runs with another workspace refuses to show its own jobs for it.
    panel: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct AjobJob {
    id: String,
    registered: bool,
    failure: Option<AjobFailure>,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AjobFailure {
    outcome: Outcome,
    #[serde(deserialize_with = "Option::deserialize")]
    exit_code: Option<i32>,
    #[serde(deserialize_with = "Option::deserialize")]
    finished_at: Option<u64>,
}

impl ReportedJob {
    fn is_valid(&self) -> bool {
        let success = |failure: &AjobFailure| {
            matches!(failure.outcome, Outcome::Exited) && failure.exit_code == Some(0)
        };
        job_id(&self.id) && !self.failure.as_ref().is_some_and(success)
    }
}

/// How a run ended without success, in the words of `ajob jobs`.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Exited,
    Failed,
    TimedOut,
    Interrupted,
    CoolingDown,
}

fn job_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn job_list(workspace: &str) -> Result<AjobJobList, String> {
    let root = normalize_existing_dir(workspace)?;
    match std::fs::metadata(root.join(".ajob")) {
        Ok(meta) if meta.is_dir() => {}
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(FAILED.into()),
        _ => return Ok(AjobJobList::default()),
    }
    let home = install_root_base()?;
    let program =
        site_launcher::resolve_executable(&home, "ajob").map_err(|_| MISSING.to_string())?;
    let report = report(&program, &root)?;
    Ok(AjobJobList {
        panel: root
            .to_str()
            .filter(|_| family_tools::console_shows(&home, "ajob", &root))
            .map(|path| format!("{:x}", Sha256::digest(path))),
        jobs: report
            .jobs
            .into_iter()
            .map(|job| AjobJob {
                registered: !matches!(job.inventory, Inventory::Unregistered),
                id: job.id,
                failure: job.failure,
            })
            .collect(),
    })
}

fn report(program: &Path, root: &Path) -> Result<Report, String> {
    let mut command = Command::new(program);
    command
        .arg("--workspace")
        .arg(root)
        .arg("jobs")
        .current_dir(root)
        .env("PATH", crate::cli_path::augmented_path());
    let output = run_command_with_timeout_and_limits(
        &mut command,
        TIMEOUT,
        OutputLimits::new(REPORT_LIMIT, 64 * 1024),
        |_, _| false,
    )
    .map_err(|_| FAILED.to_string())?;
    if output.termination != CommandTermination::Exited || output.stdout_truncated {
        return Err(FAILED.into());
    }
    match output.status.code() {
        Some(0) => serde_json::from_slice::<Report>(&output.stdout)
            .ok()
            .filter(|report| report.api == 1 && report.jobs.iter().all(ReportedJob::is_valid))
            .ok_or_else(|| FAILED.into()),
        // A release without the `jobs` command reports a usage error.
        Some(2) => Err(TOO_OLD.into()),
        _ => Err(FAILED.into()),
    }
}

pub mod ipc {
    use super::*;

    #[tauri::command]
    pub async fn ajob_job_list(workspace: String) -> Result<AjobJobList, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            crate::atomic_file::PathTransactionLease::test_stage(
                &[std::path::PathBuf::from(&workspace)],
                "worker:ajob_job_list",
            );
            job_list(&workspace)
        })
        .await
        .map_err(|error| format!("ajob_job_list_task_failed: {error}; refresh the review queue"))?
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::atomic_file::phase08_06::{boundary, Home};
    use crate::test_support::write_executable_fixture;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    /// A disposable home with a workspace that has `.ajob`.
    fn fixture() -> (Home, PathBuf) {
        let home = Home::new();
        let workspace = home.root.path().join("workspace");
        fs::create_dir_all(workspace.join(".ajob")).unwrap();
        (home, workspace)
    }

    /// Installs a fake `ajob` that records its arguments and runs `body`.
    fn install(home: &Home, body: &str) {
        let bin = home.root.path().join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        let program = bin.join("ajob");
        let calls = home.root.path().join("calls");
        write_executable_fixture(
            &program,
            format!("#!/bin/sh\necho \"$*\" >> '{}'\n{body}\n", calls.display()),
            0o755,
        )
        .unwrap();
    }

    fn calls(home: &Home) -> String {
        fs::read_to_string(home.root.path().join("calls")).unwrap_or_default()
    }

    fn write_console(home: &Home, workspace: &Path) -> PathBuf {
        let console = home.root.path().join(".agenthub/console");
        for dir in ["plugins", "workspaces"] {
            fs::create_dir_all(console.join(dir)).unwrap();
        }
        let module = home.root.path().join("plugin.ts");
        fs::write(&module, "panel").unwrap();
        fs::write(
            console.join("plugins/ajob.json"),
            serde_json::json!({
                "api": 1,
                "tool": "ajob",
                "module": module,
                "sha256": format!("{:x}", Sha256::digest("panel")),
            })
            .to_string(),
        )
        .unwrap();
        let shown = console.join("workspaces/ajob.json");
        fs::write(
            &shown,
            serde_json::json!({ "api": 1, "workspace": workspace }).to_string(),
        )
        .unwrap();
        shown
    }

    const JOBS: &str = r#"printf '%s' '{"api":1,"mode":"live","jobs":[
{"id":"backup","inventory":"aligned","dueAt":null,"outcome":"failed","verification":null,"nextAt":null,"failure":{"outcome":"failed","exitCode":7,"finishedAt":1766700000}},
{"id":"digest","inventory":"drift","dueAt":null,"outcome":"succeeded","verification":null,"nextAt":null,"failure":null},
{"id":"draft","inventory":"unregistered","dueAt":null,"outcome":null,"verification":null,"nextAt":null,"failure":null}]}'"#;

    #[test]
    fn ajob_job_list_reports_registration_and_failures() {
        let (home, workspace) = fixture();
        install(&home, JOBS);
        let list = job_list(&workspace.to_string_lossy()).unwrap();
        assert_eq!(
            serde_json::to_value(&list).unwrap(),
            serde_json::json!({ "panel": null, "jobs": [
                { "id": "backup", "registered": true,
                  "failure": { "outcome": "failed", "exitCode": 7, "finishedAt": 1766700000 } },
                { "id": "digest", "registered": true, "failure": null },
                { "id": "draft", "registered": false, "failure": null },
            ] })
        );
        assert_eq!(
            calls(&home),
            format!("--workspace {} jobs\n", workspace.display())
        );
    }

    #[test]
    fn ajob_job_list_runs_nothing_without_an_ajob_directory() {
        let (home, workspace) = fixture();
        install(&home, JOBS);
        fs::remove_dir(workspace.join(".ajob")).unwrap();
        assert_eq!(
            job_list(&workspace.to_string_lossy()).unwrap(),
            AjobJobList::default()
        );
        assert_eq!(calls(&home), "");
    }

    #[test]
    fn ajob_job_list_reduces_every_fault_to_a_fixed_line() {
        let (home, workspace) = fixture();
        let list = || job_list(&workspace.to_string_lossy()).unwrap_err();
        assert_eq!(list(), MISSING);
        for (body, expected) in [
            ("echo \"private $PWD\" >&2; exit 2", TOO_OLD),
            ("echo \"private $PWD\" >&2; exit 1", FAILED),
            ("echo not-json", FAILED),
            (r#"echo '{"api":2,"jobs":[]}'"#, FAILED),
            (
                r#"echo '{"api":1,"jobs":[{"id":"a","inventory":"new","failure":null}]}'"#,
                FAILED,
            ),
            (
                r#"echo '{"api":1,"jobs":[{"id":"/private/a","inventory":"aligned","failure":null}]}'"#,
                FAILED,
            ),
            (
                r#"echo '{"api":1,"jobs":[{"id":"a","inventory":"aligned","failure":{"outcome":"private text","exitCode":1,"finishedAt":1}}]}'"#,
                FAILED,
            ),
            (
                r#"echo '{"api":1,"jobs":[{"id":"a","inventory":"aligned"}]}'"#,
                FAILED,
            ),
            ("kill -9 $$", FAILED),
        ] {
            install(&home, body);
            assert_eq!(list(), expected, "{body}");
        }
        for failure in [
            r#"{"outcome":"exited","exitCode":0,"finishedAt":1}"#,
            r#"{"outcome":"exited","exitCode":2147483648,"finishedAt":1}"#,
            r#"{"outcome":"exited","exitCode":1,"finishedAt":-1}"#,
            r#"{"outcome":"exited","exitCode":1}"#,
            r#"{"outcome":"exited","finishedAt":1}"#,
        ] {
            install(
                &home,
                &format!(
                    r#"echo '{{"api":1,"jobs":[{{"id":"a","inventory":"aligned","failure":{failure}}}]}}'"#
                ),
            );
            assert_eq!(list(), FAILED, "{failure}");
        }
        // Anyone could replace this program, so it is not run.
        let program = home.root.path().join(".local/bin/ajob");
        fs::set_permissions(&program, fs::Permissions::from_mode(0o777)).unwrap();
        fs::remove_file(home.root.path().join("calls")).unwrap();
        assert_eq!(list(), MISSING);
        assert_eq!(calls(&home), "");
    }

    #[test]
    fn ajob_job_list_offers_the_panel_only_for_the_workspace_it_shows() {
        let (home, workspace) = fixture();
        install(&home, JOBS);
        let panel = || job_list(&workspace.to_string_lossy()).unwrap().panel;
        let root = workspace.canonicalize().unwrap();
        let digest = format!("{:x}", Sha256::digest(root.to_str().unwrap()));
        let shown = write_console(&home, &workspace);
        assert_eq!(panel().as_ref(), Some(&digest));

        fs::set_permissions(&shown, fs::Permissions::from_mode(0o666)).unwrap();
        assert_eq!(panel(), None);
        fs::set_permissions(&shown, fs::Permissions::from_mode(0o600)).unwrap();
        let other = home.root.path().join("other");
        fs::create_dir(&other).unwrap();
        write_console(&home, &other);
        assert_eq!(panel(), None);
        fs::remove_file(&shown).unwrap();
        write_console(&home, &workspace);
        assert_eq!(panel().as_ref(), Some(&digest));
        // The console loads no module that is not the registered one.
        let module = home.root.path().join("plugin.ts");
        fs::write(&module, "changed").unwrap();
        assert_eq!(panel(), None);
        fs::remove_file(&module).unwrap();
        assert_eq!(panel(), None);
        write_console(&home, &workspace);
        assert_eq!(panel().as_ref(), Some(&digest));
        let plugin = home.root.path().join(".agenthub/console/plugins/ajob.json");
        fs::write(&plugin, r#"{"api":1,"tool":"ajob"}"#).unwrap();
        assert_eq!(panel(), None);
        fs::remove_file(plugin).unwrap();
        assert_eq!(panel(), None);
    }

    #[test]
    fn ajob_job_list_starts_the_suite_launcher_by_the_name_of_the_tool() {
        let (home, workspace) = fixture();
        install(&home, "");
        let local = home.root.path().join(".local/bin/ajob");
        let bin = home.root.path().join(".agenthub/suite/bin");
        fs::create_dir_all(&bin).unwrap();
        let launcher = bin.join(".asuite-launcher");
        write_executable_fixture(
            &launcher,
            format!("#!/bin/sh\n[ \"${{0##*/}}\" = ajob ] || exit 1\n{JOBS}\n"),
            0o755,
        )
        .unwrap();
        std::os::unix::fs::symlink(".asuite-launcher", bin.join("ajob")).unwrap();
        fs::remove_file(&local).unwrap();
        std::os::unix::fs::symlink(bin.join("ajob"), &local).unwrap();
        assert_eq!(
            job_list(&workspace.to_string_lossy()).unwrap().jobs.len(),
            3
        );
    }

    #[test]
    fn ajob_job_list_worker_yields_before_resolving_tool() {
        let home = Home::new();
        let path = home.root.path();
        boundary(
            path.to_path_buf(),
            "ajob_job_list",
            ipc::ajob_job_list(path.to_string_lossy().into_owned()),
        );
    }
}
