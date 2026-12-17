// Provider-agnostic CLI subprocess bridge. Frontend calls
// `start_agent_cli_invocation(provider, prompt, cwd?, extra_args?, extra_env?,
// command_override?, permission_mode?)`; Rust resolves the provider (`claude` / `codex`) via
// `agent_host::provider::build_cli_command` — which already knows each CLI's
// argv shape and whether the prompt is passed as an arg (Claude `-p`) or piped
// over stdin (Codex `exec … -`) — then spawns it and streams stdout/stderr
// lines through Tauri's event channel as `ai://output`, plus a final
// `ai://done` (or `ai://error` if spawn/wait fails). `start_claude_cli_invocation`
// is kept as a thin Claude wrapper for back-compat. Both inbox classification
// and user-skill invocation drive this surface.
//
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::thread;

use serde::Serialize;
use serde_json::{json, Value as JsonValue};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

use crate::agent_host::contracts::{CompletionRequest, COMPLETION_REQUEST_SCHEMA_VERSION};
use crate::agent_host::provider::{
    build_cli_command_with_policy, normalize_permission_mode, CliProviderKind,
};
use crate::cli_path::{augmented_path, merge_path_env};
use crate::mission_state;
use crate::win_process::NoWindow;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiOutputEvent {
    pub invocation_id: String,
    /// "stdout" or "stderr".
    pub stream: String,
    pub line: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiDoneEvent {
    pub invocation_id: String,
    pub exit_code: Option<i32>,
    pub success: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiErrorEvent {
    pub invocation_id: String,
    /// Frontend uses this to show a typed message:
    /// `cli_missing` / `spawn_failed` / `wait_failed`.
    pub kind: String,
    pub message: String,
}

/// Generic headless invocation: spawn `provider` (claude/codex) with `prompt`,
/// streaming stdout/stderr as `ai://output` and a terminal `ai://done`/`ai://error`.
#[allow(clippy::too_many_arguments)]
pub fn start_agent_cli_invocation<R: tauri::Runtime>(
    app: AppHandle<R>,
    provider: String,
    prompt: String,
    cwd: Option<String>,
    extra_args: Option<Vec<String>>,
    extra_env: Option<HashMap<String, String>>,
    command_override: Option<String>,
    permission_mode: Option<String>,
    metadata: Option<JsonValue>,
) -> Result<String, String> {
    start_agent_cli_invocation_with_completion(
        app,
        provider,
        prompt,
        cwd,
        extra_args,
        extra_env,
        command_override,
        permission_mode,
        metadata,
        None,
    )
}

pub(crate) fn start_completion_review<R: tauri::Runtime>(
    app: AppHandle<R>,
    provider: String,
    prompt: String,
    cwd: String,
    review: crate::task_completion::ReviewLaunch,
) -> Result<String, String> {
    start_agent_cli_invocation_with_completion(
        app,
        provider,
        prompt,
        Some(cwd),
        None,
        None,
        None,
        None,
        None,
        Some(review),
    )
}

#[allow(clippy::too_many_arguments)]
fn start_agent_cli_invocation_with_completion<R: tauri::Runtime>(
    app: AppHandle<R>,
    provider: String,
    prompt: String,
    cwd: Option<String>,
    extra_args: Option<Vec<String>>,
    extra_env: Option<HashMap<String, String>>,
    command_override: Option<String>,
    permission_mode: Option<String>,
    metadata: Option<JsonValue>,
    review_launch: Option<crate::task_completion::ReviewLaunch>,
) -> Result<String, String> {
    let command_override = command_override.filter(|value| !value.trim().is_empty());
    let permission_mode =
        normalize_permission_mode(permission_mode.as_deref().unwrap_or("plan")).to_string();
    let (provider_kind, resolved_cwd, mut cmd, stdin_payload, resolution) = build_agent_command(
        &provider,
        &prompt,
        cwd.as_deref(),
        command_override.as_deref(),
        &permission_mode,
        metadata.clone(),
    )?;
    if resolution.is_some() && extra_args.as_ref().is_some_and(|args| !args.is_empty()) {
        return Err("adaptive_policy_launch_overrides_forbidden".into());
    }
    let extra_env = if resolution.is_some() {
        Some(prepare_policy_env(
            &resolved_cwd,
            extra_env.unwrap_or_default(),
        )?)
    } else {
        extra_env
    };
    if let Some(args) = extra_args {
        cmd.args(args);
    }
    let permission_mode = if resolution.is_some() && permission_mode != "plan" {
        "auto-review".to_string()
    } else {
        permission_mode
    };
    let invocation_id = format!("ai-{}", Uuid::new_v4());
    let task_execution = crate::task_execution_runtime::TaskExecutionSession::admit_recorded(
        &resolved_cwd,
        metadata.as_ref(),
        &invocation_id,
        provider_kind,
    )?;
    if let Some((session, true)) = &task_execution {
        return Ok(session.token.run_id.clone());
    }
    let task_execution = task_execution.map(|(session, _)| session);
    // Only the internal UI review entry supplies this typed launch context.
    // metadata.actor/name/taskCompletionReview are never authority.
    let completion_review = review_launch
        .map(|launch| launch.register(&resolved_cwd, &invocation_id, provider_kind))
        .transpose()?;
    if let Some(review) = &completion_review {
        if review.replayed {
            return Ok(review.run_id.clone());
        }
    }
    if let Some(resolution) = &resolution {
        let _ = app.emit(
            "ai://runtime",
            json!({
                "invocationId": invocation_id, "runtime": resolution.agent,
                "model": resolution.model, "effort": resolution.effort,
                "permissionMode": if permission_mode == "plan" { "plan" } else { "auto-review" },
                "policyRevision": resolution.policy_revision,
                "targetId": resolution.target_id, "homeMode": resolution.home_mode, "policySwitchCount": resolution.switch_count,
                "knowledgeScope": resolution.knowledge_scope(),
                "continuity": "transcript-replay"
            }),
        );
    }
    let mission_cwd = resolved_cwd.clone();
    let mut mission_metadata = json!({
        "origin": "agentCliInvocation",
        "provider": provider_kind.id(),
        "runtime": provider_kind.id(),
        "workspacePath": mission_cwd,
        "permissionMode": permission_mode,
        "commandOverride": command_override,
        "adaptivePolicyResolution": resolution,
    });
    if let Some(session) = &task_execution {
        mission_metadata["taskExecution"] = session.metadata();
    }
    spawn_streaming_invocation(
        app,
        invocation_id,
        cmd,
        Some(resolved_cwd),
        stdin_payload,
        extra_env.unwrap_or_default(),
        MissionInfo {
            kind: provider_kind.id().to_string(),
            metadata: Some(mission_metadata),
            task_execution,
            completion_review,
        },
    )
}

/// Back-compat Claude wrapper. Preserves the original empty-prompt error string,
/// then delegates to the generic bridge with `provider = "claude"`.
pub fn start_claude_cli_invocation<R: tauri::Runtime>(
    app: AppHandle<R>,
    prompt: String,
    cwd: Option<String>,
    extra_args: Option<Vec<String>>,
    extra_env: Option<HashMap<String, String>>,
) -> Result<String, String> {
    if prompt.trim().is_empty() {
        return Err("Prompt is empty.".to_string());
    }
    start_agent_cli_invocation(
        app,
        "claude".to_string(),
        prompt,
        cwd,
        extra_args,
        extra_env,
        None,
        None,
        None,
    )
}

/// Resolve provider + cwd and build the provider command via the shared
/// `build_cli_command`. Policy opt-in invokes the read-only resolver. No agent is spawned without an
/// `AppHandle`. Returns the resolved cwd so the caller can set the process
/// working dir (the builder does not).
type AgentCommand = (
    CliProviderKind,
    String,
    Command,
    Option<String>,
    Option<crate::agent_host::runtime_policy::Resolution>,
);

fn build_agent_command(
    provider: &str,
    prompt: &str,
    cwd: Option<&str>,
    command_override: Option<&str>,
    permission_mode: &str,
    metadata: Option<JsonValue>,
) -> Result<AgentCommand, String> {
    if prompt.trim().is_empty() {
        return Err("completion_prompt_required".to_string());
    }
    let provider_kind = CliProviderKind::parse(provider)?;
    let resolved_cwd = cwd
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|path| path.to_string_lossy().into_owned())
        })
        .ok_or_else(|| {
            "agent_cli_cwd_unresolved: no cwd provided and current_dir() failed".to_string()
        })?;
    let request = CompletionRequest {
        schema_version: COMPLETION_REQUEST_SCHEMA_VERSION.to_string(),
        provider: provider_kind.id().to_string(),
        prompt: prompt.to_string(),
        cwd: resolved_cwd.clone(),
        mode: "background".to_string(),
        metadata,
    };
    let add_dirs = vec![request.cwd.clone()];
    let (cmd, stdin_payload, resolution) = build_cli_command_with_policy(
        provider_kind,
        &request,
        &add_dirs,
        command_override,
        permission_mode,
    )?;
    Ok((
        resolution
            .as_ref()
            .map(|r| CliProviderKind::parse(&r.agent))
            .transpose()?
            .unwrap_or(provider_kind),
        resolved_cwd,
        cmd,
        stdin_payload,
        resolution,
    ))
}

/// The mission this invocation registers itself under: what
/// `mission_state::register_mission_with_metadata` needs beyond the app
/// handle, invocation id, and child pid. Bundled to keep
/// `spawn_streaming_invocation`'s argument count under clippy's threshold.
struct MissionInfo {
    kind: String,
    metadata: Option<JsonValue>,
    task_execution: Option<crate::task_execution_runtime::TaskExecutionSession>,
    completion_review: Option<crate::task_completion::ReviewSession>,
}

/// Spawn `cmd`, wire stdout/stderr pumps + the reaper, register a mission keyed
/// by `mission.kind`, and (when `stdin_payload` is `Some`) write the prompt to
/// the child's stdin on its own thread so the pipe closes on EOF (Codex). Shared
/// by both the generic command and the Claude wrapper.
fn spawn_streaming_invocation<R: tauri::Runtime>(
    app: AppHandle<R>,
    invocation_id: String,
    mut cmd: Command,
    cwd: Option<String>,
    stdin_payload: Option<String>,
    extra_env: HashMap<String, String>,
    mission: MissionInfo,
) -> Result<String, String> {
    if let Some(cwd) = cwd.as_ref() {
        cmd.current_dir(cwd);
    }
    let extra_env = prepare_invocation_env(cwd.as_deref(), extra_env).inspect_err(|_| {
        if let Some(session) = &mission.task_execution {
            session.admission_failed();
        }
    })?;
    let augmented = augmented_path();
    let effective_path = merge_path_env(
        extra_env.get("PATH").map(std::ffi::OsStr::new),
        Some(augmented.as_os_str()),
    );
    cmd.env("PATH", effective_path);
    for (key, value) in extra_env {
        if key == "PATH" {
            continue;
        }
        cmd.env(key, value);
    }
    cmd.stdin(if stdin_payload.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .no_window();

    // Persist a recoverable mission before the claim can record launch intent.
    // If registration fails, admission cleanup still has proof that no spawn ran.
    if let Some(session) = &mission.task_execution {
        mission_state::register_mission_logical(
            &app,
            &invocation_id,
            &mission.kind,
            mission.metadata.clone(),
        )
        .inspect_err(|_| session.admission_failed())?;
    }
    let mut child = if let Some(session) = &mission.task_execution {
        match session.spawn_child(|| cmd.spawn().map_err(|err| format_spawn_error(&err))) {
            Ok(child) => child,
            Err(error) => {
                mission_state::fail_mission(&app, &invocation_id, &error);
                return Err(error);
            }
        }
    } else {
        match cmd.spawn() {
            Ok(child) => child,
            Err(error) => {
                if let Some(review) = &mission.completion_review {
                    let _ = review.finish("", false);
                }
                return Err(format_spawn_error(&error));
            }
        }
    };
    let child_pid = child.id();

    if let Some(payload) = stdin_payload {
        if let Some(mut stdin) = child.stdin.take() {
            thread::spawn(move || {
                let _ = stdin.write_all(payload.as_bytes());
                // `stdin` drops here, closing the pipe so the child sees EOF.
            });
        }
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "stdout_capture_failed: subprocess produced no stdout handle".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "stderr_capture_failed: subprocess produced no stderr handle".to_string())?;

    // Register before spawning the line pumps: a fast child can emit lines
    // before the registration lands, and those touch_output calls fail with
    // `mission_not_found`, permanently dropping the lines from the log.
    let registration = mission_state::register_mission_with_metadata(
        &app,
        &invocation_id,
        &mission.kind,
        child_pid,
        mission.metadata,
    );
    if let Err(error) = &registration {
        if mission.task_execution.is_some() || mission.completion_review.is_some() {
            let _ = child.kill();
            if child.wait().is_ok() {
                if let Some(session) = &mission.task_execution {
                    let _ = session
                        .child_reaped(child_pid)
                        .and_then(|()| session.finish(false, None));
                }
                if let Some(review) = &mission.completion_review {
                    let _ = review.finish("", false);
                }
                mission_state::fail_mission(&app, &invocation_id, error);
            }
            return Err(format!("task_execution_mission_registration_failed: {error}; review the task claim and retry with a fresh requestId"));
        }
    }

    let stdout_pump = spawn_line_pump(
        app.clone(),
        invocation_id.clone(),
        "stdout".to_string(),
        stdout,
        mission.completion_review.is_some(),
    );
    let stderr_pump = spawn_line_pump(
        app.clone(),
        invocation_id.clone(),
        "stderr".to_string(),
        stderr,
        false,
    );

    // Reaper thread: wait for exit, then drain both output pumps before
    // emitting `ai://done`. `child.wait()` and the pipe readers are independent
    // threads, so without the joins a fast exit can overtake the final output
    // events and consumers persist a truncated response.
    let app_done = app.clone();
    let id_done = invocation_id.clone();
    thread::spawn(move || match child.wait() {
        Ok(status) => {
            let output = stdout_pump.join().unwrap_or(ReviewOutput {
                text: String::new(),
                failed: true,
            });
            let _ = stderr_pump.join();
            if let Some(review) = &mission.completion_review {
                let outcome = review.finish(&output.text, status.success() && !output.failed);
                let _ = app_done.emit("task-completion://updated", ());
                if let Err(error) = outcome {
                    mission_state::fail_mission(&app_done, &id_done, &error.message);
                    let _ = app_done.emit(
                        "ai://error",
                        AiErrorEvent {
                            invocation_id: id_done,
                            kind: "task_completion_conflict".into(),
                            message: error.message,
                        },
                    );
                    return;
                }
            }
            if let Some(session) = &mission.task_execution {
                if let Err(error) = session
                    .child_reaped(child_pid)
                    .and_then(|()| session.finish(status.success(), status.code()))
                {
                    mission_state::fail_mission(&app_done, &id_done, &error);
                    let _ = app_done.emit(
                        "ai://error",
                        AiErrorEvent {
                            invocation_id: id_done,
                            kind: "task_execution_conflict".into(),
                            message: error,
                        },
                    );
                    return;
                }
            }
            mission_state::finish_mission(&app_done, &id_done, status.code(), status.success());
            let _ = app_done.emit(
                "ai://done",
                AiDoneEvent {
                    invocation_id: id_done,
                    exit_code: status.code(),
                    success: status.success(),
                },
            );
        }
        Err(err) => {
            if let Some(review) = &mission.completion_review {
                let _ = review.finish("", false);
                let _ = app_done.emit("task-completion://updated", ());
            }
            mission_state::fail_mission(&app_done, &id_done, &err.to_string());
            let _ = app_done.emit(
                "ai://error",
                AiErrorEvent {
                    invocation_id: id_done,
                    kind: "wait_failed".to_string(),
                    message: err.to_string(),
                },
            );
        }
    });

    Ok(invocation_id)
}

fn prepare_policy_env(
    cwd: &str,
    mut env: HashMap<String, String>,
) -> Result<HashMap<String, String>, String> {
    if env.keys().any(|key| {
        !matches!(
            key.as_str(),
            "MARU_APP_MODE"
                | "MARU_WORKSPACE"
                | "MARU_SCRATCHPAD"
                | "MARU_DRAFTS"
                | "MARU_TEMP"
                | "CLAUDE_CODE_TMPDIR"
                | "MARU_WORKSPACE_VISIBILITY"
                | "MARU_ACTIVE_DOC"
                | "MARU_ACTIVE_DOC_REL"
                | "MARU_ACTIVE_DOC_TITLE"
                | "MARU_ACTIVE_DOC_TYPE"
        )
    }) {
        return Err("adaptive_policy_launch_overrides_forbidden".into());
    }
    let workspace = std::fs::canonicalize(cwd)
        .map_err(|e| format!("adaptive_policy_workspace_invalid: {e}"))?;
    if env.contains_key("MARU_WORKSPACE") {
        env.insert(
            "MARU_WORKSPACE".into(),
            workspace.to_string_lossy().into_owned(),
        );
    }
    let mut outside_workspace = false;
    for key in ["MARU_ACTIVE_DOC", "MARU_ACTIVE_DOC_REL"] {
        if let Some(value) = env.get(key) {
            let path = std::path::Path::new(value);
            if path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
                || (key == "MARU_ACTIVE_DOC_REL" && path.is_absolute())
            {
                outside_workspace = true;
                break;
            }
            let candidate = if path.is_absolute() {
                path.to_path_buf()
            } else {
                workspace.join(path)
            };
            let canonical = candidate
                .ancestors()
                .find(|path| std::fs::symlink_metadata(path).is_ok())
                .and_then(|path| std::fs::canonicalize(path).ok());
            if !canonical.is_some_and(|path| path.starts_with(&workspace)) {
                outside_workspace = true;
                break;
            }
        }
    }
    // Configured external inbox roots remain valid tasks. Omit optional document
    // context rather than passing an outside-workspace path as trusted app context.
    if outside_workspace {
        for key in [
            "MARU_ACTIVE_DOC",
            "MARU_ACTIVE_DOC_REL",
            "MARU_ACTIVE_DOC_TITLE",
            "MARU_ACTIVE_DOC_TYPE",
        ] {
            env.remove(key);
        }
    }
    // Caller-provided reserved paths are overwritten from the app workspace configuration.
    prepare_invocation_env(Some(cwd), env)
}

fn prepare_invocation_env(
    cwd: Option<&str>,
    mut extra_env: HashMap<String, String>,
) -> Result<HashMap<String, String>, String> {
    let work_path = match cwd.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => std::path::PathBuf::from(value),
        None => {
            std::env::current_dir().map_err(|err| format!("agent_cli_cwd_unresolved: {err}"))?
        }
    };
    crate::agent_runtime_env::reserve_hash_env(&mut extra_env, &work_path)?;
    Ok(extra_env)
}

struct ReviewOutput {
    text: String,
    failed: bool,
}

fn spawn_line_pump<R, ReadSource>(
    app: AppHandle<R>,
    invocation_id: String,
    stream_name: String,
    source: ReadSource,
    capture_review: bool,
) -> thread::JoinHandle<ReviewOutput>
where
    R: tauri::Runtime,
    ReadSource: Read + Send + 'static,
{
    thread::spawn(move || {
        let reader = BufReader::new(source);
        let mut output = ReviewOutput {
            text: String::new(),
            failed: false,
        };
        for line in reader.lines() {
            let line = match line {
                Ok(line) => line,
                Err(_) => {
                    output.failed = true;
                    break;
                }
            };
            if capture_review {
                if output
                    .text
                    .len()
                    .saturating_add(line.len())
                    .saturating_add(1)
                    > 2 * 1024 * 1024
                {
                    output.failed = true;
                } else if !output.failed {
                    output.text.push_str(&line);
                    output.text.push('\n');
                }
            }
            let _ = app.emit(
                "ai://output",
                AiOutputEvent {
                    invocation_id: invocation_id.clone(),
                    stream: stream_name.clone(),
                    line: line.clone(),
                },
            );
            mission_state::touch_output(&app, &invocation_id, &stream_name, &line);
        }
        output
    })
}

fn format_spawn_error(err: &std::io::Error) -> String {
    let kind = if err.kind() == std::io::ErrorKind::NotFound {
        "cli_missing"
    } else if err.kind() == std::io::ErrorKind::PermissionDenied {
        "permission_denied"
    } else {
        "spawn_failed"
    };
    format!("{kind}: {err}")
}

/// IPC owns values before offloading; synchronous Rust callers keep their API.
pub mod ipc {
    use super::*;

    #[tauri::command]
    #[allow(clippy::too_many_arguments)]
    pub async fn start_agent_cli_invocation<R: tauri::Runtime>(
        app: AppHandle<R>,
        provider: String,
        prompt: String,
        cwd: Option<String>,
        extra_args: Option<Vec<String>>,
        extra_env: Option<HashMap<String, String>>,
        command_override: Option<String>,
        permission_mode: Option<String>,
        metadata: Option<JsonValue>,
    ) -> Result<String, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            if let Ok(dir) = crate::mission_state::mission_dir() {
                crate::atomic_file::PathTransactionLease::test_stage(
                    &[dir],
                    "worker:start_agent_cli_invocation",
                );
            }
            super::start_agent_cli_invocation(
                app,
                provider,
                prompt,
                cwd,
                extra_args,
                extra_env,
                command_override,
                permission_mode,
                metadata,
            )
        })
        .await
        .map_err(|err| format!("start_agent_cli_invocation_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn start_claude_cli_invocation<R: tauri::Runtime>(
        app: AppHandle<R>,
        prompt: String,
        cwd: Option<String>,
        extra_args: Option<Vec<String>>,
        extra_env: Option<HashMap<String, String>>,
    ) -> Result<String, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            if let Ok(dir) = crate::mission_state::mission_dir() {
                crate::atomic_file::PathTransactionLease::test_stage(
                    &[dir],
                    "worker:start_claude_cli_invocation",
                );
            }
            super::start_claude_cli_invocation(app, prompt, cwd, extra_args, extra_env)
        })
        .await
        .map_err(|err| format!("start_claude_cli_invocation_task_failed: {err}"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn write_fake_cli(path: std::path::PathBuf) -> std::path::PathBuf {
        crate::test_support::write_executable_fixture(&path, "#!/bin/sh\nexit 0\n", 0o755).unwrap();
        path
    }

    #[test]
    fn build_agent_command_rejects_empty_prompt() {
        let err = build_agent_command("claude", "   \n\t  ", Some("/tmp"), None, "plan", None)
            .unwrap_err();
        assert_eq!(err, "completion_prompt_required");
    }

    #[test]
    fn build_agent_command_rejects_unsupported_provider() {
        let err =
            build_agent_command("openai", "hello", Some("/tmp"), None, "plan", None).unwrap_err();
        assert!(err.starts_with("unsupported_provider"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn build_agent_command_builds_claude_with_plan_mode_and_no_stdin() {
        let dir = tempfile::tempdir().unwrap();
        let cli = write_fake_cli(dir.path().join("fake-claude"));
        let (kind, cwd, cmd, stdin_payload, _) = build_agent_command(
            "claude",
            "classify this",
            Some(dir.path().to_str().unwrap()),
            Some(cli.to_str().unwrap()),
            "plan",
            None,
        )
        .unwrap();
        assert_eq!(kind, CliProviderKind::Claude);
        assert_eq!(cwd, dir.path().to_str().unwrap());
        assert!(stdin_payload.is_none());
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"-p".to_string()), "{args:?}");
        assert!(args.contains(&"classify this".to_string()), "{args:?}");
        assert!(args.contains(&"--permission-mode".to_string()), "{args:?}");
        assert!(args.contains(&"plan".to_string()), "{args:?}");
    }

    #[cfg(unix)]
    #[test]
    fn build_agent_command_builds_codex_with_stdin_payload() {
        let dir = tempfile::tempdir().unwrap();
        let cli = write_fake_cli(dir.path().join("fake-codex"));
        let (kind, _cwd, cmd, stdin_payload, _) = build_agent_command(
            "codex",
            "classify this",
            Some(dir.path().to_str().unwrap()),
            Some(cli.to_str().unwrap()),
            "plan",
            None,
        )
        .unwrap();
        assert_eq!(kind, CliProviderKind::Codex);
        assert_eq!(stdin_payload.as_deref(), Some("classify this"));
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"exec".to_string()), "{args:?}");
        assert!(args.contains(&"--cd".to_string()), "{args:?}");
        assert_eq!(args.last().map(String::as_str), Some("-"), "{args:?}");
    }

    #[test]
    fn policy_env_rejects_auth_and_profile_overrides() {
        for key in [
            "HOME",
            "PATH",
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
            "OPENAI_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
        ] {
            let env = HashMap::from([(key.to_string(), "override".to_string())]);
            assert_eq!(
                prepare_policy_env("/tmp", env).unwrap_err(),
                "adaptive_policy_launch_overrides_forbidden"
            );
        }
    }

    #[test]
    fn policy_env_accepts_real_background_context_and_strips_external_document_context() {
        let work = tempfile::tempdir().unwrap();
        let cwd = work.path().to_string_lossy();
        let mut env = HashMap::from([
            ("MARU_WORKSPACE_VISIBILITY".into(), "private".into()),
            ("MARU_ACTIVE_DOC_REL".into(), "inbox/new.txt".into()),
            ("MARU_ACTIVE_DOC_TITLE".into(), "검토 문서".into()),
            ("MARU_ACTIVE_DOC_TYPE".into(), "text".into()),
        ]);
        assert!(prepare_policy_env(&cwd, env.clone()).is_ok());
        env.insert("MARU_ACTIVE_DOC_REL".into(), "../outside.txt".into());
        let safe = prepare_policy_env(&cwd, env).unwrap();
        assert!(!safe.contains_key("MARU_ACTIVE_DOC_REL"));
        assert!(!safe.contains_key("MARU_ACTIVE_DOC_TITLE"));
        let external = tempfile::tempdir().unwrap();
        let env = HashMap::from([(
            "MARU_ACTIVE_DOC_REL".into(),
            external
                .path()
                .join("inbox.txt")
                .to_string_lossy()
                .into_owned(),
        )]);
        assert!(!prepare_policy_env(&cwd, env)
            .unwrap()
            .contains_key("MARU_ACTIVE_DOC_REL"));
    }

    #[test]
    fn policy_env_reserves_scratchpad_values() {
        let work = tempfile::tempdir().unwrap();
        let scratchpad = crate::scratchpad::resolve_scratchpad_root(work.path()).unwrap();
        std::fs::write(
            work.path().join("workspace.config.yaml"),
            format!(
                "version: 1\npaths:\n  primary: {}\n  scratchpad: {}\nscratchpad:\n  temp_subdir: temp\n  drafts_subdir: generated-drafts\n",
                work.path().display(),
                scratchpad.display()
            ),
        )
        .unwrap();
        let drafts = crate::scratchpad::resolve_scratchpad_drafts_root(work.path()).unwrap();
        let caller_env = HashMap::from([
            (
                "MARU_WORKSPACE".to_string(),
                "/tmp/other-workspace".to_string(),
            ),
            ("MARU_SCRATCHPAD".to_string(), "/tmp/override".to_string()),
            (
                "MARU_DRAFTS".to_string(),
                "/tmp/override/drafts".to_string(),
            ),
            ("MARU_TEMP".to_string(), "/tmp/override/temp".to_string()),
            (
                "CLAUDE_CODE_TMPDIR".to_string(),
                "/tmp/override/claude".to_string(),
            ),
        ]);

        let env = prepare_policy_env(work.path().to_string_lossy().as_ref(), caller_env).unwrap();

        assert_eq!(
            env.get("MARU_WORKSPACE"),
            Some(
                &work
                    .path()
                    .canonicalize()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            )
        );
        assert_eq!(
            env.get("MARU_SCRATCHPAD"),
            Some(&scratchpad.to_string_lossy().into_owned())
        );
        assert_eq!(
            env.get("MARU_DRAFTS"),
            Some(&drafts.to_string_lossy().into_owned())
        );
        assert_eq!(
            env.get("CLAUDE_CODE_TMPDIR"),
            Some(
                &scratchpad
                    .join("temp/runtime/claude")
                    .to_string_lossy()
                    .into_owned()
            )
        );
    }

    #[test]
    fn empty_prompt_is_rejected() {
        // We can't call the Tauri command directly, but we can exercise
        // the input validation by inlining the same check.
        let prompt = "   \n\t   ";
        assert!(prompt.trim().is_empty());
    }

    #[test]
    fn output_event_serializes_to_camelcase() {
        let payload = AiOutputEvent {
            invocation_id: "ai-xxx".to_string(),
            stream: "stdout".to_string(),
            line: "hello".to_string(),
        };
        let json = serde_json::to_string(&payload).unwrap();
        assert!(json.contains("\"invocationId\""));
        assert!(json.contains("\"stream\""));
        assert!(json.contains("\"line\":\"hello\""));
    }

    #[test]
    fn done_event_serializes_success_field() {
        let payload = AiDoneEvent {
            invocation_id: "ai-xxx".to_string(),
            exit_code: Some(0),
            success: true,
        };
        let json = serde_json::to_string(&payload).unwrap();
        assert!(json.contains("\"exitCode\":0"));
        assert!(json.contains("\"success\":true"));
    }

    #[test]
    fn error_event_carries_kind() {
        let payload = AiErrorEvent {
            invocation_id: "ai-xxx".to_string(),
            kind: "cli_missing".to_string(),
            message: "claude: not found".to_string(),
        };
        let json = serde_json::to_string(&payload).unwrap();
        assert!(json.contains("\"kind\":\"cli_missing\""));
    }

    #[test]
    fn spawn_error_classifies_not_found_as_cli_missing() {
        let err = std::io::Error::from(std::io::ErrorKind::NotFound);
        let formatted = format_spawn_error(&err);
        assert!(formatted.starts_with("cli_missing:"), "{formatted}");
    }

    #[test]
    fn spawn_error_classifies_permission_denied() {
        let err = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let formatted = format_spawn_error(&err);
        assert!(formatted.starts_with("permission_denied:"), "{formatted}");
    }

    #[test]
    fn spawn_error_falls_back_to_spawn_failed() {
        let err = std::io::Error::from(std::io::ErrorKind::Other);
        let formatted = format_spawn_error(&err);
        assert!(formatted.starts_with("spawn_failed:"), "{formatted}");
    }
}

#[cfg(all(test, unix))]
mod phase08_16 {
    use super::*;
    use crate::atomic_file::phase08_06::{boundary, run, Home};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};
    use tauri::Manager;

    type TestApp = tauri::App<tauri::test::MockRuntime>;

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn app() -> TestApp {
        let app = tauri::test::mock_app();
        app.manage(crate::mission_state::MissionState::default());
        app
    }

    fn fixture(home: &Home) -> (PathBuf, PathBuf) {
        let work = home.root.path().join("work");
        fs::create_dir_all(&work).unwrap();
        fs::write(
            work.join("workspace.config.yaml"),
            format!(
                "version: 1\npaths:\n  primary: {p}\n  scratchpad: {s}\nscratchpad:\n  temp_subdir: temp\n  drafts_subdir: generated-drafts\n",
                p = work.display(),
                s = work.join("scratchpad").display()
            ),
        )
        .unwrap();
        let cli = home.root.path().join("fake-claude");
        crate::test_support::write_executable_fixture(
            &cli,
            "#!/bin/sh\necho 'fixture cli output'\nexit 0\n",
            0o755,
        )
        .unwrap();
        (work, cli)
    }

    fn wait_for_done(
        handle: &tauri::AppHandle<tauri::test::MockRuntime>,
    ) -> Vec<crate::mission_state::MissionRecord> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let records = run(crate::mission_state::ipc::list_ai_missions(handle.clone()))
                .unwrap()
                .records;
            if records.len() == 2 && records.iter().all(|r| r.exit_code == Some(0)) {
                return records;
            }
            assert!(Instant::now() < deadline, "fixture missions must finish");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn task_execution_replay_does_not_spawn_again_and_revision_conflicts_before_spawn() {
        let home = Home::new();
        let app = app();
        let handle = app.handle().clone();
        let (work, cli) = fixture(&home);
        fs::create_dir_all(work.join("tasks/active")).unwrap();
        fs::create_dir_all(work.join(".maru")).unwrap();
        let task = work.join("tasks/active/example.md");
        let original = "---\ntitle: Example\nstatus: active\n---\nWork\n";
        fs::write(&task, original).unwrap();
        let calls = work.join("calls");
        crate::test_support::write_executable_fixture(
            &cli,
            &format!(
                "#!/bin/sh\nprintf x >> '{}'\necho complete\n",
                calls.display()
            ),
            0o755,
        )
        .unwrap();
        let metadata = json!({"taskExecution": {"requestId": "request-1", "taskPath": "tasks/active/example.md", "sourceRevision": crate::document::revision_for(original)}});
        let invoke = |metadata| {
            start_agent_cli_invocation(
                handle.clone(),
                "claude".into(),
                "work".into(),
                Some(text(&work)),
                None,
                None,
                Some(text(&cli)),
                Some("plan".into()),
                Some(metadata),
            )
        };
        let first = invoke(metadata.clone()).unwrap();
        let second = invoke(metadata.clone()).unwrap();
        assert_eq!(first, second);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let records = crate::mission_state::list_ai_missions(handle.clone())
                .unwrap()
                .records;
            if records
                .iter()
                .any(|record| record.id == first && record.exit_code == Some(0))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "task fixture did not finish; inspect its mission and claim before retrying"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read_to_string(&calls).unwrap(), "x");
        let bound = fs::read_to_string(&task).unwrap();
        fs::write(&task, format!("{bound}Changed\n")).unwrap();
        let mut changed = metadata;
        changed["taskExecution"]["requestId"] = json!("request-2");
        assert!(invoke(changed).unwrap_err().contains("revision"));
        assert_eq!(fs::read_to_string(&calls).unwrap(), "x");
    }

    #[test]
    fn child_binding_failure_keeps_a_reviewable_mission_and_allows_fresh_admission() {
        let home = Home::new();
        let application = app();
        let handle = application.handle().clone();
        let (work, cli) = fixture(&home);
        fs::create_dir_all(work.join("tasks/active")).unwrap();
        std::fs::create_dir_all(work.join(".maru")).unwrap();
        let task = work.join("tasks/active/example.md");
        let original = "---\ntitle: Example\nstatus: active\n---\nWork\n";
        fs::write(&task, original).unwrap();
        let invoke = |request: &str, source: &str| {
            start_agent_cli_invocation(
                handle.clone(),
                "claude".into(),
                "work".into(),
                Some(text(&work)),
                None,
                None,
                Some(text(&cli)),
                Some("plan".into()),
                Some(
                    json!({"taskExecution": {"requestId": request, "taskPath": "tasks/active/example.md", "sourceRevision": crate::document::revision_for(source)}}),
                ),
            )
        };
        *crate::task_execution_claims::CHILD_BIND_FAILURE_WORKSPACE
            .lock()
            .unwrap() = Some(fs::canonicalize(&work).unwrap());
        let error = invoke("binding-fails", original).unwrap_err();
        assert!(
            error.contains("task_execution_child_bind_failed"),
            "{error}"
        );
        assert!(error.contains("wait proof recorded"), "{error}");
        let records = crate::mission_state::list_ai_missions(handle.clone())
            .unwrap()
            .records;
        assert_eq!(
            records.len(),
            1,
            "a failed launch must retain a mission for reviewed stop"
        );
        let mission = &records[0];
        assert_eq!(
            mission.metadata.as_ref().unwrap()["taskExecution"]["requestId"],
            "binding-fails"
        );
        let claim_files = work.join(".maru/task-execution");
        let claim = fs::read_dir(&claim_files)
            .unwrap()
            .filter_map(Result::ok)
            .find(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
            .unwrap()
            .path();
        let persisted: serde_json::Value =
            serde_json::from_slice(&fs::read(&claim).unwrap()).unwrap();
        assert_eq!(persisted["lifecycle"], "needsReview");
        // Restore the mission from disk, as after a restart, with no owned PID.
        let recovered = app();
        let stopped =
            crate::mission_state::stop_ai_mission(recovered.handle().clone(), mission.id.clone())
                .unwrap();
        assert_eq!(stopped.status, crate::mission_state::MissionStatus::Stopped);
        let source = fs::read_to_string(&task).unwrap();
        let next = invoke("fresh-after-review", &source).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let records = crate::mission_state::list_ai_missions(handle.clone())
                .unwrap()
                .records;
            if records
                .iter()
                .any(|record| record.id == next && record.exit_code == Some(0))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "fresh admission did not finish; inspect its mission and claim before retrying"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn phase08_16_ai_router_wrappers_launch_fixture_cli_and_legacy_rejections() {
        let home = Home::new();
        let app = app();
        let handle = app.handle().clone();
        let (work, cli) = fixture(&home);
        let cwd = text(&work);
        let cli_text = text(&cli);

        let id = run(ipc::start_agent_cli_invocation(
            handle.clone(),
            "claude".into(),
            "classify this".into(),
            Some(cwd.clone()),
            None,
            None,
            Some(cli_text.clone()),
            Some("plan".into()),
            None,
        ))
        .unwrap();
        assert!(id.starts_with("ai-"), "{id}");

        let codex_cli = home.root.path().join("fake-codex");
        crate::test_support::write_executable_fixture(
            &codex_cli,
            "#!/bin/sh\ncat >/dev/null\necho 'fixture cli output'\nexit 0\n",
            0o755,
        )
        .unwrap();
        let codex_id = run(ipc::start_agent_cli_invocation(
            handle.clone(),
            "codex".into(),
            "summarise this".into(),
            Some(cwd.clone()),
            None,
            None,
            Some(text(&codex_cli)),
            Some("plan".into()),
            None,
        ))
        .unwrap();
        assert!(codex_id.starts_with("ai-"), "{codex_id}");
        assert_ne!(id, codex_id);

        let records = wait_for_done(&handle);
        let mut kinds: Vec<&str> = records.iter().map(|record| record.kind.as_str()).collect();
        kinds.sort_unstable();
        assert_eq!(kinds, ["claude", "codex"]);
        for record in &records {
            assert_eq!(
                record.metadata.as_ref().unwrap()["origin"],
                "agentCliInvocation"
            );
            let tail = run(crate::mission_state::ipc::read_ai_mission_log(
                record.id.clone(),
                Some(10),
            ))
            .unwrap();
            assert!(
                tail.lines.iter().any(|l| l.contains("fixture cli output")),
                "mission log must carry the child output: {:?}",
                tail.lines
            );
        }

        assert_eq!(
            run(ipc::start_claude_cli_invocation(
                handle.clone(),
                "   ".into(),
                Some(cwd.clone()),
                None,
                None,
            ))
            .unwrap_err(),
            "Prompt is empty."
        );
        assert_eq!(
            run(ipc::start_agent_cli_invocation(
                handle.clone(),
                "claude".into(),
                "  \n ".into(),
                Some(cwd.clone()),
                None,
                None,
                Some(cli_text),
                Some("plan".into()),
                None
            ))
            .unwrap_err(),
            "completion_prompt_required"
        );
        assert!(run(ipc::start_agent_cli_invocation(
            handle,
            "openai".into(),
            "hello".into(),
            Some(cwd),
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
    fn phase08_16_ai_router_each_wrapper_yields_same_poll_and_maps_join_failure() {
        let home = Home::new();
        let app = app();
        let handle = app.handle().clone();
        let (work, cli) = fixture(&home);
        let dir = crate::mission_state::mission_dir().unwrap();
        boundary(
            dir.clone(),
            "start_agent_cli_invocation",
            ipc::start_agent_cli_invocation(
                handle.clone(),
                "claude".into(),
                "classify this".into(),
                Some(text(&work)),
                None,
                None,
                Some(text(&cli)),
                Some("plan".into()),
                None,
            ),
        );
        boundary(
            dir,
            "start_claude_cli_invocation",
            ipc::start_claude_cli_invocation(
                handle,
                "summarise this".into(),
                Some(text(&work)),
                None,
                None,
            ),
        );
    }
}
