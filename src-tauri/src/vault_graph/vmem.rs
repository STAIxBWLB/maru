use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::atomic_file::{with_path_transactions, PathTransactionRequest};
use crate::command_output::{
    run_command_with_timeout_and_limits, CommandTermination, OutputLimits,
};
use crate::site_launcher::{resolve_tool, TrustedTool};
use crate::skill_host::fs::install_root_base;
use crate::vault::normalize_existing_dir;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmemGraphSnapshotRequest {
    pub vault: String,
    page: Option<String>,
    semantic_k: Option<u8>,
    min_score: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmemGraphLinkRequest {
    pub vault: String,
    action: String,
    from: String,
    to: String,
    relation: String,
    #[serde(default = "bidirectional_default")]
    bidirectional: bool,
    #[serde(default)]
    confirmed: bool,
    fingerprint: Option<String>,
}

fn bidirectional_default() -> bool {
    true
}

fn trusted_vmem() -> Result<TrustedTool, String> {
    resolve_tool(&install_root_base()?, "vmem", "@staix/vault-mem")
}

fn invoke_vmem(tool: &TrustedTool, root: &Path, args: &[OsString]) -> Result<Vec<u8>, String> {
    let mut command = Command::new(&tool.bun);
    command
        .arg(&tool.entry)
        .args(args)
        .current_dir(root)
        .env("PATH", crate::cli_path::augmented_path())
        .env_remove("BUN_OPTIONS")
        .env_remove("NODE_OPTIONS")
        .env_remove("BASH_ENV")
        .env_remove("ENV");
    let output = run_command_with_timeout_and_limits(
        &mut command,
        Duration::from_secs(30),
        OutputLimits::new(8 * 1024 * 1024, 64 * 1024),
        |_, _| false,
    )
    .map_err(|error| format!("vmem_graph_spawn_failed: {error}; check the vmem installation"))?;
    if output.termination != CommandTermination::Exited || output.stdout_truncated {
        return Err("vmem_graph_output_incomplete: command timed out or exceeded the response limit; refresh Graph and retry".into());
    }
    if !output.status.success() {
        let detail = refusal_issues(&output.stdout)
            .or_else(|| refusal_issues(&output.stderr))
            .unwrap_or_else(|| format!("vmem exited with {}", output.status));
        return Err(format!(
            "vmem_graph_command_refused: {detail}; check the registered vault and retry"
        ));
    }
    Ok(output.stdout)
}

// JSON mode puts policy and validation refusals in a typed receipt. Do not
// forward raw terminal output, which may contain unrelated content.
fn refusal_issues(bytes: &[u8]) -> Option<String> {
    let receipt: Value = serde_json::from_slice(bytes).ok()?;
    let issues = receipt["issues"].as_array()?;
    let summaries: Vec<_> = issues
        .iter()
        .filter(|issue| issue["severity"] == "error")
        .filter_map(|issue| {
            let code = issue["code"].as_str()?;
            if code.is_empty()
                || code.len() > 48
                || !code
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
            {
                return None;
            }
            let message: String = issue["message"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .filter(|ch| !ch.is_control())
                .take(320)
                .collect();
            Some(if message.is_empty() {
                code.to_owned()
            } else {
                format!("{code}: {message}")
            })
        })
        .take(3)
        .collect();
    (!summaries.is_empty()).then(|| summaries.join(" · "))
}

fn decode(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| "vmem_graph_invalid_response: expected a JSON object; check the installed vmem version and retry".into())
}

fn registered_vault(tool: &TrustedTool, root: &Path) -> Result<(String, PathBuf), String> {
    let bytes = invoke_vmem(
        tool,
        root,
        &["vaults".into(), "list".into(), "--json".into()],
    )?;
    let entries: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| {
        "vmem_graph_registry_invalid: check the output of vmem vaults list --json".to_string()
    })?;
    let mut matches = entries.iter().filter_map(|entry| {
        let candidate = PathBuf::from(entry["path"].as_str()?);
        let id = entry["id"].as_str().filter(|id| option_arg(id))?;
        (candidate.is_absolute() && candidate.canonicalize().ok()?.as_path() == root)
            .then_some((id.to_string(), candidate))
    });
    match (matches.next(), matches.next()) {
        (Some(vault), None) => Ok(vault),
        _ => Err(
            "vmem_graph_vault_unresolved: register the selected vault once with vmem vaults add"
                .into(),
        ),
    }
}

fn option_arg(value: &str) -> bool {
    !value.trim().is_empty() && !value.starts_with('-') && !value.contains('\0')
}

fn snapshot_args(
    vault_id: &str,
    request: &VmemGraphSnapshotRequest,
) -> Result<Vec<OsString>, String> {
    let mut args = vec!["graph".into(), "snapshot".into(), vault_id.into()];
    if let Some(page) = &request.page {
        if !option_arg(page) {
            return Err("vmem_graph_invalid_page: restart Graph from its first page".into());
        }
        args.extend([OsString::from("--page"), page.into()]);
    }
    match (request.semantic_k, request.min_score) {
        (None, None) => {}
        (Some(k @ 1..=20), Some(score)) if (0.0..=1.0).contains(&score) => args.extend([
            "--semantic-k".into(),
            k.to_string().into(),
            "--min-score".into(),
            score.to_string().into(),
        ]),
        _ => {
            return Err("vmem_graph_invalid_semantic_options: choose 1 to 20 neighbors and a minimum score between 0 and 1".into())
        }
    }
    args.push("--json".into());
    Ok(args)
}

pub(super) fn snapshot(request: VmemGraphSnapshotRequest) -> Result<Value, String> {
    let root = normalize_existing_dir(&request.vault)?;
    let tool = trusted_vmem()?;
    let (id, _) = registered_vault(&tool, &root)?;
    let args = snapshot_args(&id, &request)?;
    decode(&invoke_vmem(&tool, &root, &args)?)
}

pub(super) fn proposals(workspace: String) -> Result<Value, String> {
    let vault = super::vault_graph_root(workspace.clone()).unwrap_or(workspace);
    let root = normalize_existing_dir(&vault)?;
    let tool = trusted_vmem()?;
    let (id, _) = registered_vault(&tool, &root)?;
    list_proposals(&id, |args| invoke_vmem(&tool, &root, args))
}

fn list_proposals(
    id: &str,
    mut run: impl FnMut(&[OsString]) -> Result<Vec<u8>, String>,
) -> Result<Value, String> {
    let mut items = Vec::new();
    let mut cursors = std::collections::HashSet::new();
    let mut next = None::<String>;
    loop {
        let mut args = vec!["proposal".into(), "list".into(), id.into(), "--json".into()];
        if let Some(cursor) = next.take() {
            args.extend([OsString::from("--after"), cursor.into()]);
        }
        let response = decode(&run(&args)?)?;
        let issues = response["issues"]
            .as_array()
            .ok_or("vmem_proposal_invalid_response: update vmem and refresh the review queue")?;
        if issues.iter().any(|issue| issue["severity"] == "error") {
            return Err(
                "vmem_proposal_list_refused: check the proposal store in the vmem console".into(),
            );
        }
        let page = response["items"]
            .as_array()
            .ok_or("vmem_proposal_invalid_response: update vmem and refresh the review queue")?;
        for row in page {
            let text = |field: &str| row[field].as_str().filter(|value| !value.is_empty());
            let (Some(proposal_id), Some(path), Some(created_at)) =
                (text("id"), text("path"), text("createdAt"))
            else {
                return Err(
                    "vmem_proposal_invalid_row: check the proposal store in the vmem console"
                        .into(),
                );
            };
            if row["state"] != "pending" || row["vault"] != id {
                return Err(
                    "vmem_proposal_invalid_scope: check the selected vault in the vmem console"
                        .into(),
                );
            }
            items.push(
                json!({ "id": proposal_id, "vault": id, "path": path, "createdAt": created_at }),
            );
        }
        match response.get("nextCursor") {
            Some(Value::Null) => return Ok(Value::Array(items)),
            Some(Value::String(cursor)) if option_arg(cursor) && cursors.insert(cursor.clone()) => {
                next = Some(cursor.clone());
            }
            _ => return Err(
                "vmem_proposal_invalid_cursor: refresh the review queue or check the vmem console"
                    .into(),
            ),
        }
    }
}

fn link_args(vault_id: &str, request: &VmemGraphLinkRequest) -> Result<Vec<OsString>, String> {
    if request.action != "link" {
        return Err("vmem_graph_unsupported_action: select Link in Graph".into());
    }
    if !matches!(
        request.relation.as_str(),
        "supports" | "contradicts" | "extends" | "applies-to" | "context-for"
    ) || !option_arg(&request.from)
        || !option_arg(&request.to)
    {
        return Err(
            "vmem_graph_invalid_link: choose two notes and a supported link relation".into(),
        );
    }
    let mut args = vec![
        "link".into(),
        vault_id.into(),
        request.from.as_str().into(),
        request.to.as_str().into(),
        "--relation".into(),
        request.relation.as_str().into(),
    ];
    if !request.bidirectional {
        args.push("--one-way".into());
    }
    args.push("--json".into());
    Ok(args)
}

fn link_with(
    root: &Path,
    request: &VmemGraphLinkRequest,
    args: Vec<OsString>,
    mut run: impl FnMut(&[OsString]) -> Result<Vec<u8>, String>,
    before_write: impl FnOnce() -> Result<(), String>,
) -> Result<Value, String> {
    let mut preview_args = args.clone();
    preview_args.extend([
        OsString::from("--dry-run"),
        OsString::from("--expected-root"),
        root.as_os_str().into(),
    ]);
    let bytes = run(&preview_args)?;
    let reply = decode(&bytes)?;
    if reply["ok"] != true || reply["preview"] != true || !reply["changes"].is_array() {
        return Err("vmem_graph_invalid_preview: vmem did not return a successful link preview; refresh Graph and retry".into());
    }
    let changes = reply["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            change["path"]
                .as_str()
                .filter(|path| !path.is_empty())
                .map(|target| json!({ "op": "link", "target": target }))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(
            "vmem_graph_invalid_preview: link preview omitted a target path; update vmem and retry",
        )?;
    let mut hash = Sha256::new();
    hash.update(&bytes);
    hash.update(root.as_os_str().as_encoded_bytes());
    let fingerprint = format!("{:x}", hash.finalize());
    if !request.confirmed || request.fingerprint.as_deref() != Some(fingerprint.as_str()) {
        return Ok(json!({
            "ok": true,
            "needsConfirm": true,
            "stale": request.confirmed,
            "fingerprint": fingerprint,
            "verb": "link",
            "changes": changes,
        }));
    }
    before_write()?;
    let mut write_args = args;
    write_args.extend([OsString::from("--expected-root"), root.as_os_str().into()]);
    let reply = decode(&run(&write_args)?)?;
    if reply["ok"] != true || reply["preview"] == true || !reply["applied"].is_boolean() {
        return Err("vmem_graph_invalid_write_receipt: refresh the vault and inspect its log before retrying".into());
    }
    Ok(json!({ "ok": true, "applied": reply["applied"], "receipt": reply }))
}

pub(super) fn link(request: VmemGraphLinkRequest) -> Result<Value, String> {
    if !Path::new(&request.vault).is_absolute() {
        return Err("vmem_graph_invalid_root: select a vault using its absolute directory".into());
    }
    let root = normalize_existing_dir(&request.vault)?;
    let tool = trusted_vmem()?;
    let selected = Path::new(&request.vault);
    let admission = PathTransactionRequest::new([root.clone(), selected.to_path_buf()])?
        .require_parent(&root)?;
    with_path_transactions(admission, |lease| {
        let (id, registered_root) = registered_vault(&tool, &root)?;
        let args = link_args(&id, &request)?;
        link_with(
            &registered_root,
            &request,
            args,
            |args| invoke_vmem(&tool, &root, args),
            || lease.revalidate_paths(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> VmemGraphLinkRequest {
        serde_json::from_value(json!({
            "vault": "/vault", "action": "link", "from": "notes/alpha.md",
            "to": "notes/beta.md", "relation": "supports", "bidirectional": false
        }))
        .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn vmem_snapshot_fake_worker_preserves_opaque_page_and_semantic_options() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let entry = root.join("fake-vmem.sh");
        std::fs::write(
            &entry,
            r#"set -eu
test "$1" = graph
test "$2" = snapshot
test "$3" = fixture
test "$4" = --page
test "$5" = 'opaque;token'
test "$6" = --semantic-k
test "$7" = 3
test "$8" = --min-score
test "$9" = 0.5
test "${10}" = --json
printf '{"nextPage":"second"}'
"#,
        )
        .unwrap();
        let tool = TrustedTool {
            bun: "/bin/sh".into(),
            entry: entry.clone(),
            program: entry,
            home: root.into(),
            version: "0.19.2".into(),
            ownership: "test",
        };
        let request = VmemGraphSnapshotRequest {
            vault: root.to_string_lossy().into_owned(),
            page: Some("opaque;token".into()),
            semantic_k: Some(3),
            min_score: Some(0.5),
        };
        let args = snapshot_args("fixture", &request).unwrap();
        assert_eq!(
            decode(&invoke_vmem(&tool, root, &args).unwrap()).unwrap()["nextPage"],
            "second"
        );
    }

    #[test]
    fn vmem_link_confirms_only_the_current_preview() {
        let root = Path::new("/vault");
        let mut request = request();
        let args = link_args("fixture", &request).unwrap();
        let preview = || {
            Ok(
                br#"{"ok":true,"preview":true,"changes":[{"path":"notes/alpha.md","sha256":"a"}]}"#
                    .to_vec(),
            )
        };
        let first = link_with(
            root,
            &request,
            args.clone(),
            |args| {
                assert!(args.iter().any(|arg| arg == "--dry-run"));
                assert!(args.iter().any(|arg| arg == "--one-way"));
                preview()
            },
            || panic!("preview cannot write"),
        )
        .unwrap();
        assert_eq!(first["changes"][0]["target"], "notes/alpha.md");
        request.confirmed = true;
        request.fingerprint = first["fingerprint"].as_str().map(str::to_owned);
        let stale = link_with(root, &request, args.clone(), |args| {
            assert!(args.iter().any(|arg| arg == "--dry-run"));
            Ok(br#"{"ok":true,"preview":true,"changes":[{"path":"notes/alpha.md","sha256":"b"}]}"#.to_vec())
        }, || panic!("stale confirmation cannot write")).unwrap();
        assert_eq!(stale["stale"], true);
        assert_ne!(first["fingerprint"], stale["fingerprint"]);
        let mut calls = 0;
        let confirmed = link_with(
            root,
            &request,
            args,
            |args| {
                calls += 1;
                if calls == 1 {
                    assert!(args.iter().any(|arg| arg == "--dry-run"));
                    preview()
                } else {
                    assert!(!args.iter().any(|arg| arg == "--dry-run"));
                    assert_eq!(args[args.len() - 2], "--expected-root");
                    assert_eq!(args[args.len() - 1], root.as_os_str());
                    Ok(br#"{"ok":true,"applied":true}"#.to_vec())
                }
            },
            || Ok(()),
        )
        .unwrap();
        assert_eq!(confirmed["applied"], true);
        assert_eq!(calls, 2);
    }

    #[cfg(unix)]
    #[test]
    fn vmem_proposal_list_surfaces_structured_subprocess_refusal() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let entry = root.join("fake-vmem.sh");
        std::fs::write(&entry, r#"printf '%s' '{"ok":false,"issues":[{"code":"VAULT_DRIFT","severity":"error","message":"The selected vault changed."}]}'
printf '%s' 'unstructured diagnostic' >&2
exit 1
"#).unwrap();
        let tool = TrustedTool {
            bun: "/bin/sh".into(),
            entry: entry.clone(),
            program: entry,
            home: root.into(),
            version: "0.19.2".into(),
            ownership: "test",
        };
        let error = list_proposals("fixture", |args| invoke_vmem(&tool, root, args)).unwrap_err();
        assert!(error.contains("VAULT_DRIFT: The selected vault changed."));
        assert!(!error.contains("unstructured diagnostic"));
    }

    #[test]
    fn vmem_proposal_list_reads_pending_pages_without_writing() {
        let mut calls = 0;
        let result = list_proposals("fixture", |args| {
            calls += 1;
            assert_eq!(args[0], "proposal");
            assert_eq!(args[1], "list");
            assert_eq!(args[2], "fixture");
            assert_eq!(args[3], "--json");
            Ok(if calls == 1 {
                assert_eq!(args.len(), 4);
                br#"{"items":[{"id":"proposal","vault":"fixture","path":"notes/alpha.md","state":"pending","createdAt":"2026-12-04T00:00:00Z"}],"nextCursor":"cursor","issues":[]}"#.to_vec()
            } else {
                assert_eq!(args[4], "--after");
                assert_eq!(args[5], "cursor");
                br#"{"items":[],"nextCursor":null,"issues":[]}"#.to_vec()
            })
        }).unwrap();
        assert_eq!(calls, 2);
        assert_eq!(result[0]["path"], "notes/alpha.md");
        assert_eq!(
            list_proposals("fixture", |_| Ok(
                br#"{"items":[],"nextCursor":null,"issues":[]}"#.to_vec()
            ))
            .unwrap(),
            json!([])
        );
        assert!(list_proposals("fixture", |_| Err("vmem unavailable".into())).is_err());
        assert!(list_proposals("fixture", |_| Ok(
            br#"{"items":[],"nextCursor":null,"issues":[{"severity":"error"}]}"#.to_vec()
        ))
        .is_err());
    }

    #[test]
    fn vmem_untrusted_binary_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("vmem");
        std::fs::write(&bin, "untrusted executable").unwrap();
        assert!(crate::site_launcher::resolve_tool_at(
            home.path(),
            "vmem",
            "@staix/vault-mem",
            &bin
        )
        .is_err());
    }
}
