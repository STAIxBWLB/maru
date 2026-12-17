// Tauri command that drives the five-role structured loop (`roles.rs`) against a
// real CLI provider (Claude/Codex). The loop runs lead → planner → worker →
// reviewer (plus an advisor when high-risk/ambiguous) with bounded rework, then
// emits a single `maru_skill_proposal_v1` proposal.
//
// Because the loop performs several sequential CLI spawns (each potentially tens
// of seconds), the command returns the run id immediately and runs the loop on a
// worker thread — matching the fire-and-forget model of `ai_router`/`dispatch`.
// Progress is observable two ways:
//   1. run events under `<cwd>/.maru/runs/skills/<run_id>/events.jsonl`
//      (`run.started` / `role.output` / `proposal.created` / `run.completed|failed`),
//      so the existing `SkillRunsPanel` review→apply path reconstructs the proposal
//      with no new apply code; and
//   2. a logical mission + `ai://done` / `ai://error` events.
use serde_json::json;
use std::thread;

use tauri::{AppHandle, Emitter};
use uuid::Uuid;

use crate::agent_host::event_store::{append_run_event_payload, validate_run_id};
use crate::agent_host::provider::{normalize_permission_mode, CliProviderAdapter, CliProviderKind};
use crate::agent_host::roles::{run_five_role_loop, FiveRoleLoopInput};
use crate::ai_router::{AiDoneEvent, AiErrorEvent};
use crate::mission_state;

#[allow(clippy::too_many_arguments)]
pub fn agent_run_structured_loop<R: tauri::Runtime>(
    app: AppHandle<R>,
    provider: String,
    directive: String,
    cwd: String,
    high_risk: Option<bool>,
    ambiguous: Option<bool>,
    max_rework: Option<usize>,
    run_id: Option<String>,
    command_override: Option<String>,
    permission_mode: Option<String>,
    metadata: Option<serde_json::Value>,
) -> Result<String, String> {
    if directive.trim().is_empty() {
        return Err("five_role_directive_required".to_string());
    }
    if cwd.trim().is_empty() {
        return Err("agent_run_cwd_required".to_string());
    }
    let mut provider_kind = CliProviderKind::parse(&provider)?;
    let probe_request = crate::agent_host::contracts::CompletionRequest {
        schema_version: crate::agent_host::contracts::COMPLETION_REQUEST_SCHEMA_VERSION.into(),
        provider: provider.clone(),
        prompt: directive.clone(),
        cwd: cwd.clone(),
        mode: "background".into(),
        metadata: metadata.clone(),
    };
    let mut metadata = metadata;
    let resolution = super::runtime_policy::options(&probe_request)?
        .as_ref()
        .map(|options| super::runtime_policy::resolve(&probe_request, options))
        .transpose()?;
    if let Some(resolution) = &resolution {
        provider_kind = super::runtime_policy::validate(resolution)?;
        if command_override
            .as_ref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            return Err("adaptive_policy_command_override_forbidden".into());
        }
        metadata
            .get_or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or("adaptive_policy_metadata_invalid")?
            .insert(
                "adaptiveContinuation".into(),
                serde_json::to_value(resolution.checkpoint(true)).map_err(|e| e.to_string())?,
            );
        // Freeze the complete configuration within the role loop; any drift stops before spawn.
        let mut options =
            super::runtime_policy::options(&probe_request)?.ok_or("adaptive_policy_missing")?;
        options.agent = Some(resolution.agent.clone());
        options.workload = resolution.workload.clone();
        metadata
            .get_or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or("adaptive_policy_metadata_invalid")?
            .insert(
                "adaptivePolicy".into(),
                serde_json::to_value(options).map_err(|e| e.to_string())?,
            );
    }
    let run_id = match run_id {
        Some(id) => {
            validate_run_id(&id)?;
            id
        }
        None => format!("ai-{}", Uuid::new_v4()),
    };
    let high_risk = high_risk.unwrap_or(false);
    let ambiguous = ambiguous.unwrap_or(false);
    let max_rework = max_rework.unwrap_or(1);
    let command_override = command_override.filter(|value| !value.trim().is_empty());
    let requested_permission =
        normalize_permission_mode(permission_mode.as_deref().unwrap_or("plan"));
    let permission_mode = if resolution.is_some() && requested_permission != "plan" {
        "auto-review".to_string()
    } else {
        requested_permission.to_string()
    };

    let task_execution = crate::task_execution_runtime::TaskExecutionSession::admit_recorded(
        &cwd,
        metadata.as_ref(),
        &run_id,
        provider_kind,
    )?;
    if let Some((session, true)) = &task_execution {
        return Ok(session.token.run_id.clone());
    }
    let task_execution = task_execution.map(|(session, _)| session);

    // Write `run.started` up-front so an invalid cwd fails fast (propagated to
    // the caller). The top-level `runtimeProvider` lets the redacted-summary
    // export surface the provider without exposing prompt bodies.
    let admission_result = (|| {
        append_run_event_payload(
            &cwd,
            &run_id,
            "run.started",
            "maru.structured_loop",
            json!({
                "runtimeProvider": provider_kind.id(),
                "adaptivePolicyResolution": resolution,
                "directive": directive,
                "highRisk": high_risk,
                "ambiguous": ambiguous,
                "maxRework": max_rework,
                "permissionMode": permission_mode,
                "commandOverride": command_override,
            }),
        )?;

        let mut mission_metadata = json!({
            "origin": "structuredLoop",
            "provider": provider_kind.id(),
            // Mirror the skill-dispatch mission shape for labels and review/apply.
            "runtime": provider_kind.id(),
            "adaptivePolicyResolution": resolution,
            "workspacePath": task_execution.as_ref().map(|session| session.workspace().to_string_lossy().into_owned()).unwrap_or_else(|| cwd.clone()),
            "skillName": "Structured run",
            "permissionMode": permission_mode,
            "commandOverride": command_override,
        });
        if let Some(session) = &task_execution {
            mission_metadata["taskExecution"] = session.metadata();
        }
        mission_state::register_mission_logical(
            &app,
            &run_id,
            provider_kind.id(),
            Some(mission_metadata),
        )?;

        Ok::<(), String>(())
    })();
    if let Err(error) = admission_result {
        if let Some(session) = &task_execution {
            session.admission_failed();
        }
        return Err(error);
    }

    let input = FiveRoleLoopInput {
        directive,
        cwd: cwd.clone(),
        high_risk,
        ambiguous,
        max_rework,
    };
    let add_dirs = vec![cwd.clone()];

    let app_thread = app.clone();
    let run_id_thread = run_id.clone();
    let cwd_thread = cwd;
    thread::spawn(move || {
        let mut provider_started = false;
        let result = (|| {
            let mut input = input;
            // General agent calls have no skill binding. Only the explicit
            // skill-compose flow resolves and reads skill content here on
            // the worker, never while the synchronous command is returning.
            let skill_env = if let Some(skill_id) = metadata
                .as_ref()
                .and_then(|value| value.get("skillId"))
                .and_then(|value| value.as_str())
            {
                let raw_prompt = metadata.as_ref().and_then(|value| value.get("skillPrompt")).and_then(|value| value.as_str())
                    .ok_or("skill_run_prompt_missing: resend this skill run from Compose with its original prompt")?;
                let context = metadata
                    .as_ref()
                    .and_then(|value| value.get("skillContext"))
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                let context = serde_json::from_value(context).map_err(|error| format!("skill_run_context_invalid: {error}; resend the skill run with valid context"))?;
                let composition = crate::skill_host::dispatch::compose(
                    skill_id.into(),
                    raw_prompt.into(),
                    Some(input.cwd.clone()),
                    context,
                )?;
                input.directive = composition.prompt;
                Some(composition.extra_env)
            } else {
                None
            };
            let mut adapter =
                CliProviderAdapter::new(provider_kind, add_dirs, command_override, permission_mode)
                    .with_metadata(metadata)
                    .with_skill_env(skill_env)
                    .with_task_execution(task_execution.clone())
                    // Each call's usage is appended when the call ends, so a
                    // failed, cancelled or interrupted run keeps it (maru#431).
                    .with_usage_sink(cwd_thread.clone(), run_id_thread.clone());
            provider_started = true;
            let result = run_five_role_loop(&mut adapter, input);
            // One retry for receipts whose append failed mid-run; anything
            // still pending marks the run's usage as incomplete.
            let pending = adapter.flush_pending_usage();
            if pending > 0 {
                if let Err(err) = append_run_event_payload(
                    &cwd_thread,
                    &run_id_thread,
                    crate::agent_host::usage::USAGE_INCOMPLETE_EVENT,
                    "maru.structured_loop",
                    json!({ "pending": pending }),
                ) {
                    eprintln!(
                        "maru: usage incomplete marker not recorded for run {run_id_thread}: {pending} pending: {err}"
                    );
                }
            }
            result
        })();
        let result = result.and_then(|result| {
            if let Some(session) = &task_execution {
                session.finish(result.status == "passed", Some(0))?;
            }
            Ok(result)
        });
        match result {
            Ok(result) => {
                for role_output in &result.role_outputs {
                    let _ = append_run_event_payload(
                        &cwd_thread,
                        &run_id_thread,
                        "role.output",
                        &role_output.role,
                        json!({ "role": role_output.role, "content": role_output.content }),
                    );
                }
                let success = result.status == "passed";
                // Only a reviewer-approved ("passed") proposal is applicable. A
                // proposal that failed the structured review must NOT surface as
                // `proposal.created`, or SkillRunsPanel would let it be applied.
                if success {
                    if let Some(proposal) = &result.proposal {
                        let _ = append_run_event_payload(
                            &cwd_thread,
                            &run_id_thread,
                            "proposal.created",
                            "maru.structured_loop",
                            json!({ "proposal": proposal }),
                        );
                    }
                }
                let _ = append_run_event_payload(
                    &cwd_thread,
                    &run_id_thread,
                    "run.completed",
                    "maru.structured_loop",
                    json!({
                        "status": result.status,
                        "iterations": result.iterations,
                        "advisorCalled": result.advisor_called,
                        "result": result,
                    }),
                );
                mission_state::finish_mission(&app_thread, &run_id_thread, Some(0), success);
                let _ = app_thread.emit(
                    "ai://done",
                    AiDoneEvent {
                        invocation_id: run_id_thread.clone(),
                        exit_code: Some(0),
                        success,
                    },
                );
            }
            Err(err) => {
                if let Some(session) = &task_execution {
                    if !provider_started {
                        session.admission_failed();
                    }
                    if let Err(error) = session.finish(false, None) {
                        eprintln!(
                            "maru: task execution {} needs review: {error}",
                            session.token.run_id
                        );
                    }
                }
                let _ = append_run_event_payload(
                    &cwd_thread,
                    &run_id_thread,
                    "run.failed",
                    "maru.structured_loop",
                    json!({ "error": err }),
                );
                mission_state::fail_mission(&app_thread, &run_id_thread, &err);
                let _ = app_thread.emit(
                    "ai://error",
                    AiErrorEvent {
                        invocation_id: run_id_thread.clone(),
                        kind: "loop_failed".to_string(),
                        message: err,
                    },
                );
            }
        }
    });

    Ok(run_id)
}

/// IPC owns values before offloading; synchronous Rust callers keep their API.
pub mod ipc {
    use super::*;

    #[tauri::command]
    #[allow(clippy::too_many_arguments)]
    pub async fn agent_run_structured_loop<R: tauri::Runtime>(
        app: AppHandle<R>,
        provider: String,
        directive: String,
        cwd: String,
        high_risk: Option<bool>,
        ambiguous: Option<bool>,
        max_rework: Option<usize>,
        run_id: Option<String>,
        command_override: Option<String>,
        permission_mode: Option<String>,
        metadata: Option<serde_json::Value>,
    ) -> Result<String, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            crate::atomic_file::PathTransactionLease::test_stage(
                &[std::path::PathBuf::from(&cwd)],
                "worker:agent_run_structured_loop",
            );
            super::agent_run_structured_loop(
                app,
                provider,
                directive,
                cwd,
                high_risk,
                ambiguous,
                max_rework,
                run_id,
                command_override,
                permission_mode,
                metadata,
            )
        })
        .await
        .map_err(|err| format!("agent_run_structured_loop_task_failed: {err}"))?
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use crate::agent_host::provider::{CliProviderAdapter, CliProviderKind};
    #[cfg(unix)]
    use crate::agent_host::roles::{run_five_role_loop, FiveRoleLoopInput};

    #[cfg(unix)]
    fn write_fake_cli(path: std::path::PathBuf, script: &str) -> std::path::PathBuf {
        crate::test_support::write_executable_fixture(&path, script, 0o755).unwrap();
        path
    }

    #[test]
    fn composition_failure_before_spawn_releases_ownership_for_a_fresh_request() {
        use tauri::Manager;
        let home = crate::atomic_file::phase08_06::Home::new();
        let work = home.root.path().join("precompose");
        std::fs::create_dir_all(work.join("tasks/active")).unwrap();
        std::fs::create_dir_all(work.join(".maru")).unwrap();
        let path = work.join("tasks/active/task.md");
        std::fs::write(&path, "---\nstatus: active\n---\nTask\n").unwrap();
        let app = tauri::test::mock_app();
        app.manage(crate::mission_state::MissionState::default());
        for index in 0..2 {
            let run_id = format!("precompose-{index}");
            let request = serde_json::json!({"requestId": format!("composition-{index}"), "taskPath": "tasks/active/task.md", "sourceRevision": crate::document::revision_for(&std::fs::read_to_string(&path).unwrap())});
            let mut metadata =
                serde_json::json!({"taskExecution": request, "skillId": "fixture-only"});
            if index == 1 {
                metadata["skillPrompt"] = serde_json::json!("work");
                metadata["skillContext"] = serde_json::json!({"invalid":"context"});
            }
            super::agent_run_structured_loop(
                app.handle().clone(),
                "claude".into(),
                "work".into(),
                work.to_string_lossy().into_owned(),
                None,
                None,
                None,
                Some(run_id.clone()),
                None,
                None,
                Some(metadata),
            )
            .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let rows = crate::mission_state::list_ai_missions(app.handle().clone())
                    .unwrap()
                    .records;
                if rows.iter().any(|row| {
                    row.id == run_id && row.status == crate::mission_state::MissionStatus::Failed
                }) {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "pre-spawn failure did not settle; inspect mission and claim fixtures"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let fresh = serde_json::json!({"taskExecution": {"requestId": format!("fresh-{index}"), "taskPath": "tasks/active/task.md", "sourceRevision": crate::document::revision_for(&std::fs::read_to_string(&path).unwrap())}});
            let (session, replayed) = crate::task_execution_runtime::TaskExecutionSession::admit(
                work.to_str().unwrap(),
                Some(&fresh),
                &format!("fresh-run-{index}"),
            )
            .unwrap()
            .unwrap();
            assert!(!replayed);
            session.admission_failed();
        }
    }

    // Proves the real CLI adapter composes with the five-role loop end-to-end: a
    // counter-file fake CLI returns lead → plan → proposal → passing-review across
    // its four sequential calls, and the loop converges to a parsed proposal.
    #[cfg(unix)]
    #[test]
    fn structured_loop_with_cli_adapter_converges_to_proposal() {
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("count");
        let script = format!(
            "#!/bin/sh\nN=$(cat '{c}' 2>/dev/null || echo 0)\nN=$((N+1))\necho \"$N\" > '{c}'\ncase \"$N\" in\n1) echo 'lead directive' ;;\n2) echo 'a plan' ;;\n3) echo '{{\"summary\":\"do it\",\"files\":[],\"commands\":[],\"risks\":[],\"requiresApproval\":true,\"schemaVersion\":\"maru_skill_proposal_v1\"}}' ;;\n*) echo '{{\"passed\":true,\"findings\":[]}}' ;;\nesac\n",
            c = count.display()
        );
        let cli = write_fake_cli(dir.path().join("fake-claude"), &script);
        let mut adapter = CliProviderAdapter::new(
            CliProviderKind::Claude,
            vec![dir.path().to_string_lossy().into_owned()],
            Some(cli.to_string_lossy().into_owned()),
            "plan".to_string(),
        );
        let result = run_five_role_loop(
            &mut adapter,
            FiveRoleLoopInput {
                directive: "do work".to_string(),
                cwd: dir.path().to_string_lossy().into_owned(),
                high_risk: false,
                ambiguous: false,
                max_rework: 1,
            },
        )
        .unwrap();
        assert_eq!(result.status, "passed");
        assert!(result.proposal.is_some());
        assert_eq!(result.iterations, 1);
    }
}

#[cfg(all(test, unix))]
mod phase08_16 {
    use super::*;
    use crate::atomic_file::phase08_06::{boundary, run, Home};
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};
    use tauri::Manager;

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn fixture(home: &Home) -> (std::path::PathBuf, std::path::PathBuf) {
        let work = home.root.path().join("loop-work");
        fs::create_dir_all(&work).unwrap();
        let count = work.join("count");
        let script = format!(
            "#!/bin/sh\nN=$(cat '{c}' 2>/dev/null || echo 0)\nN=$((N+1))\necho \"$N\" > '{c}'\ncase \"$N\" in\n1) echo 'lead directive' ;;\n2) echo 'a plan' ;;\n3) echo '{{\"summary\":\"do it\",\"files\":[],\"commands\":[],\"risks\":[],\"requiresApproval\":true,\"schemaVersion\":\"maru_skill_proposal_v1\"}}' ;;\n*) echo '{{\"passed\":true,\"findings\":[]}}' ;;\nesac\n",
            c = count.display()
        );
        let cli = home.root.path().join("fake-claude");
        crate::test_support::write_executable_fixture(&cli, script, 0o755).unwrap();
        (work, cli)
    }

    #[test]
    fn phase08_16_structured_loop_wrapper_runs_fixture_cli_to_proposal() {
        let home = Home::new();
        let app = tauri::test::mock_app();
        app.manage(crate::mission_state::MissionState::default());
        let handle = app.handle().clone();
        let (work, cli) = fixture(&home);
        let cwd = text(&work);

        let run_id = run(ipc::agent_run_structured_loop(
            handle.clone(),
            "claude".into(),
            "do work".into(),
            cwd.clone(),
            None,
            None,
            Some(1),
            None,
            Some(text(&cli)),
            Some("plan".into()),
            None,
        ))
        .unwrap();
        assert!(run_id.starts_with("ai-"), "{run_id}");

        let events_path = crate::agent_host::event_store::run_events_path(&cwd, &run_id).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let raw = loop {
            if let Ok(raw) = fs::read_to_string(&events_path) {
                if raw.contains("\"run.completed\"") {
                    break raw;
                }
            }
            assert!(Instant::now() < deadline, "structured loop must complete");
            std::thread::sleep(Duration::from_millis(15));
        };
        assert!(raw.contains("\"run.started\""));
        assert!(raw.contains("\"role.output\""));
        assert!(raw.contains("\"usage.recorded\""));
        assert!(raw.contains("\"proposal.created\""));
        assert!(raw.contains("\"passed\""));

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let records = run(crate::mission_state::ipc::list_ai_missions(handle.clone()))
                .unwrap()
                .records;
            // The record can still read Running just after run.completed is written.
            if let Some(record) = records.iter().find(|r| {
                r.id == run_id && r.status != crate::mission_state::MissionStatus::Running
            }) {
                assert_eq!(record.status, crate::mission_state::MissionStatus::Done);
                assert_eq!(record.exit_code, Some(0));
                break;
            }
            assert!(Instant::now() < deadline, "mission must settle done");
            std::thread::sleep(Duration::from_millis(15));
        }

        assert_eq!(
            run(ipc::agent_run_structured_loop(
                handle.clone(),
                "claude".into(),
                "  ".into(),
                cwd.clone(),
                None,
                None,
                None,
                None,
                None,
                None,
                None
            ))
            .unwrap_err(),
            "five_role_directive_required"
        );
        assert_eq!(
            run(ipc::agent_run_structured_loop(
                handle.clone(),
                "claude".into(),
                "work".into(),
                "  ".into(),
                None,
                None,
                None,
                None,
                None,
                None,
                None
            ))
            .unwrap_err(),
            "agent_run_cwd_required"
        );
        assert!(run(ipc::agent_run_structured_loop(
            handle,
            "openai".into(),
            "work".into(),
            cwd,
            None,
            None,
            None,
            None,
            None,
            None,
            None
        ))
        .unwrap_err()
        .starts_with("unsupported_provider"));
    }

    #[test]
    fn phase08_16_structured_loop_wrapper_yields_same_poll_and_maps_join_failure() {
        let home = Home::new();
        let app = tauri::test::mock_app();
        app.manage(crate::mission_state::MissionState::default());
        let handle = app.handle().clone();
        let (work, cli) = fixture(&home);
        boundary(
            work.clone(),
            "agent_run_structured_loop",
            ipc::agent_run_structured_loop(
                handle,
                "claude".into(),
                "do work".into(),
                text(&work),
                None,
                None,
                Some(1),
                None,
                Some(text(&cli)),
                Some("plan".into()),
                None,
            ),
        );
    }
}
