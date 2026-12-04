//! Read-only resolution of askill-owned skill files and shared helpers.
use crate::command_output::{
    run_command_with_timeout_and_limits, CommandTermination, OutputLimits,
};
use crate::ipc_error::SKILL_RESOLUTION_FAILED;
use crate::skill_host::fs as host_fs;
use crate::win_process::NoWindow;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

pub(crate) const SKILL_SETUP: &str =
    "run `asuite update askill`, or `npm i -g @staix/agent-skills` without agent-suite, then run `askill env sync --apply`";
const SKILL_CAP: u64 = 256 * 1024;

#[derive(Debug)]
pub(crate) struct ResolvedSkill {
    pub name: String,
    pub skill_md: PathBuf,
    pub content: String,
    pub env_path: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AskillResolution {
    name: String,
    skill_md: PathBuf,
    dir: PathBuf,
    installable: bool,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum SkillCommandError {
    Resolution(crate::ipc_error::IpcError),
    Legacy(String),
}

impl From<String> for SkillCommandError {
    fn from(message: String) -> Self {
        match message.split_once(": ") {
            Some((SKILL_RESOLUTION_FAILED, detail)) => {
                Self::Resolution(crate::ipc_error::IpcError {
                    code: SKILL_RESOLUTION_FAILED.into(),
                    message: detail.into(),
                })
            }
            _ => Self::Legacy(message),
        }
    }
}

impl std::fmt::Display for SkillCommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Resolution(error) => std::fmt::Display::fmt(error, formatter),
            Self::Legacy(message) => formatter.write_str(message),
        }
    }
}

fn skill_error(reason: impl std::fmt::Display) -> String {
    format!("{SKILL_RESOLUTION_FAILED}: {reason}; {SKILL_SETUP}")
}

fn skill_location_error(reason: impl std::fmt::Display) -> String {
    format!("{SKILL_RESOLUTION_FAILED}: {reason}; check AGENTHUB_HOME and the permissions and links in the skills directory")
}

pub(crate) fn skill_name(reference: &str) -> Result<String, String> {
    let name = reference
        .trim()
        .split_once("::")
        .map_or(reference.trim(), |(_, name)| name);
    if name.is_empty()
        || name.len() > 128
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(skill_error("expected a skill name such as inbox-process"));
    }
    Ok(name.to_ascii_lowercase())
}

pub(crate) fn skills_root() -> Result<PathBuf, String> {
    let home = host_fs::install_root_base().map_err(skill_location_error)?;
    let override_home =
        host_fs::test_maru_home_override().is_some() || cfg!(feature = "native-e2e");
    let root = if override_home {
        home.join(".agenthub")
    } else {
        std::env::var_os("AGENTHUB_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".agenthub"))
    };
    if !root.is_absolute() {
        return Err(skill_location_error(
            "AGENTHUB_HOME must be an absolute directory",
        ));
    }
    Ok(root.join("skills"))
}

fn read_skill(path: &Path, directory: &Path) -> Result<(PathBuf, String), String> {
    if !path.is_absolute() || path.file_name().and_then(|name| name.to_str()) != Some("SKILL.md") {
        return Err(skill_error("expected an absolute SKILL.md path"));
    }
    let path = path
        .canonicalize()
        .map_err(|error| skill_location_error(format!("cannot resolve SKILL.md: {error}")))?;
    if path.parent() != Some(directory)
        || path.file_name().and_then(|name| name.to_str()) != Some("SKILL.md")
    {
        return Err(skill_error(
            "SKILL.md resolves outside the declared skill directory",
        ));
    }
    let metadata = fs::metadata(&path)
        .map_err(|error| skill_error(format!("cannot inspect SKILL.md: {error}")))?;
    if !metadata.is_file() || metadata.len() > SKILL_CAP {
        return Err(skill_error("SKILL.md must be a regular file up to 256 KiB"));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(&path)
        .map_err(|error| skill_error(format!("cannot open SKILL.md: {error}")))?;
    let opened = file.metadata().map_err(skill_error)?;
    if !opened.is_file() || opened.len() > SKILL_CAP {
        return Err(skill_error(
            "opened SKILL.md must be a regular file up to 256 KiB",
        ));
    }
    let mut contents = String::new();
    file.take(SKILL_CAP + 1)
        .read_to_string(&mut contents)
        .map_err(|error| skill_error(format!("cannot read UTF-8 SKILL.md: {error}")))?;
    if contents.len() as u64 > SKILL_CAP {
        return Err(skill_error("SKILL.md exceeds 256 KiB"));
    }
    Ok((path, contents))
}

enum ActiveSkill {
    Local(PathBuf, String),
    ExternalLink(PathBuf),
}

fn active_skill(root: &Path, name: &str) -> Result<Option<ActiveSkill>, String> {
    let alias = root.join("active").join(name);
    let path = alias.join("SKILL.md");
    match fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(skill_error(format!(
                "cannot inspect active SKILL.md: {error}"
            )))
        }
    }
    let root = root.canonicalize().map_err(skill_location_error)?;
    let directory = alias.canonicalize().map_err(skill_location_error)?;
    if directory.starts_with(root) {
        if directory.file_name().and_then(|part| part.to_str()) != Some(name) {
            return Err(skill_error("active skill directory has the wrong name"));
        }
        let (path, content) = read_skill(&path, &directory)?;
        return Ok(Some(ActiveSkill::Local(path, content)));
    }
    let alias_metadata = fs::symlink_metadata(alias).map_err(skill_error)?;
    if !alias_metadata.file_type().is_symlink() {
        return Err(skill_error("active skill directory escapes its catalog"));
    }
    // askill setup may point directly into its npm package or a configured
    // source. Resolve the name with askill before reading an external target.
    Ok(Some(ActiveSkill::ExternalLink(directory)))
}

fn resolve_skill_file(
    root: &Path,
    name: &str,
    resolve_with_askill: impl FnOnce() -> Result<(PathBuf, String), String>,
) -> Result<(PathBuf, String), String> {
    match active_skill(root, name)? {
        Some(ActiveSkill::Local(path, content)) => Ok((path, content)),
        Some(ActiveSkill::ExternalLink(directory)) => {
            let (path, content) = resolve_with_askill()?;
            if path.parent() != Some(directory.as_path()) {
                return Err(skill_error(
                    "active link does not match the path reported by askill",
                ));
            }
            Ok((path, content))
        }
        None => resolve_with_askill(),
    }
}

fn askill_skill(root: &Path, name: &str) -> Result<(PathBuf, String), String> {
    let bytes = run_askill(root, &["resolve", name, "--json"], 16 * 1024)?;
    decode_askill_skill(&bytes, name)
}

fn run_askill(root: &Path, args: &[&str], limit: usize) -> Result<Vec<u8>, String> {
    let home = host_fs::install_root_base().map_err(skill_error)?;
    let (bun, entry) = crate::site_launcher::resolve_askill(&home)
        .map_err(|error| format!("{SKILL_RESOLUTION_FAILED}: {error}"))?;
    let hub_home = root
        .parent()
        .ok_or_else(|| skill_error("skills root has no parent"))?;
    let mut command = Command::new(bun);
    command
        .arg(entry)
        .args(args)
        .current_dir(&home)
        .env("AGENTHUB_HOME", hub_home)
        .no_window();
    let output = run_command_with_timeout_and_limits(
        &mut command,
        Duration::from_secs(3),
        OutputLimits::new(limit, 4 * 1024),
        |_, _| false,
    )
    .map_err(|error| skill_error(format!("cannot run askill {}: {error}", args[0])))?;
    if output.termination != CommandTermination::Exited
        || !output.status.success()
        || output.stdout_truncated
    {
        return Err(skill_error(format!(
            "askill {} did not return bounded JSON",
            args[0]
        )));
    }
    Ok(output.stdout)
}

fn decode_askill_skill(bytes: &[u8], name: &str) -> Result<(PathBuf, String), String> {
    let reported: AskillResolution = serde_json::from_slice(bytes)
        .map_err(|_| skill_error("askill returned invalid resolution JSON"))?;
    if reported.name != name || !reported.dir.is_absolute() {
        return Err(skill_error(
            "askill returned a different skill or a relative directory",
        ));
    }
    if !reported.installable {
        return Err(skill_error(format!(
            "askill reports that {name} is unavailable for setup"
        )));
    }
    let dir = reported.dir.canonicalize().map_err(skill_location_error)?;
    read_skill(&reported.skill_md, &dir)
}

fn validate_skill_frontmatter(content: &str, resolved_name: &str) -> Result<(), String> {
    use serde_yaml::Value;

    let (yaml, _) = crate::frontmatter::split_yaml(content)?;
    let meta = crate::frontmatter::parse_yaml_mapping(yaml)
        .map_err(|error| format!("frontmatter_yaml_invalid: {error}"))?;
    let text = |key| {
        meta.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let name = text("name").ok_or("name_required")?;
    if name != resolved_name {
        return Err(format!(
            "name_mismatch: expected {resolved_name}, found {name}"
        ));
    }
    text("description").ok_or("description_required")?;
    if let Some(runtime) = text("runtime") {
        if !matches!(
            runtime,
            "generic" | "claude" | "claude-code" | "codex" | "codex-cli"
        ) {
            return Err(format!("runtime_unsupported: {runtime}"));
        }
    }
    if let Some(schema) = meta
        .get("schema_version")
        .or_else(|| meta.get("schemaVersion"))
    {
        match schema {
            Value::Number(number) if number.as_i64() == Some(1) => {}
            Value::String(value)
                if matches!(
                    value.as_str(),
                    "maru_skill_frontmatter_v1" | "agent_os_skill_frontmatter_v1"
                ) => {}
            _ => return Err("schema_version_unsupported".into()),
        }
    }
    for (value, error) in [
        (
            meta.get("allowed-tools")
                .or_else(|| meta.get("allowed_tools")),
            "allowed_tools_invalid",
        ),
        (meta.get("triggers"), "triggers_invalid"),
    ] {
        if value.is_some_and(|value| !matches!(value, Value::Sequence(_) | Value::String(_))) {
            return Err(error.into());
        }
    }
    Ok(())
}

pub(crate) fn resolve_skill(reference: &str) -> Result<ResolvedSkill, String> {
    let name = skill_name(reference)?;
    let root = skills_root()?;
    let (skill_md, content) = resolve_skill_file(&root, &name, || askill_skill(&root, &name))?;
    validate_skill_frontmatter(&content, &name).map_err(|cause| {
        format!(
            "skill_frontmatter_invalid: {cause} in {}; fix the skill frontmatter or reinstall it via askill ({SKILL_SETUP})",
            skill_md.display()
        )
    })?;
    Ok(ResolvedSkill {
        name,
        skill_md,
        content,
        env_path: shared_env_path()?,
    })
}

pub(crate) fn shared_env_path() -> Result<Option<PathBuf>, String> {
    let env = skills_root()?.join("env");
    let current = match env.join("current").canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(skill_location_error(format!(
                "cannot inspect shared skill environment: {error}"
            )))
        }
    };
    if !current.is_dir() || !current.starts_with(env.canonicalize().map_err(skill_location_error)?)
    {
        return Err(skill_location_error(
            "shared skill environment resolves outside its environment store",
        ));
    }
    Ok(Some(current))
}

pub(crate) fn env_vars_for_runs(work: Option<&Path>) -> Result<BTreeMap<String, String>, String> {
    env_vars_for_path(shared_env_path()?.as_deref(), work)
}

pub(crate) fn env_vars_for_path(
    env: Option<&Path>,
    work: Option<&Path>,
) -> Result<BTreeMap<String, String>, String> {
    let mut vars = BTreeMap::new();
    if let Some(root) = env {
        let venv = root.join(".venv");
        let bin = venv.join(if cfg!(windows) { "Scripts" } else { "bin" });
        let path = crate::cli_path::augmented_path();
        let merged = crate::cli_path::merge_path_env(Some(bin.as_os_str()), Some(&path));
        vars.insert("PATH".into(), merged.to_string_lossy().into_owned());
        vars.insert("MARU_SKILLS_ENV".into(), host_fs::display_path(root));
        vars.insert("VIRTUAL_ENV".into(), host_fs::display_path(&venv));
        let node_modules = root.join("node_modules");
        let node_path = std::env::var_os("NODE_PATH");
        let merged =
            crate::cli_path::merge_path_env(Some(node_modules.as_os_str()), node_path.as_deref());
        vars.insert("NODE_PATH".into(), merged.to_string_lossy().into_owned());
        let lib = venv.join("lib");
        let site_packages = if cfg!(windows) {
            venv.join("Lib/site-packages")
                .is_dir()
                .then(|| venv.join("Lib/site-packages"))
        } else {
            fs::read_dir(lib)
                .ok()
                .into_iter()
                .flatten()
                .take(32)
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("python"))
                .map(|entry| entry.path().join("site-packages"))
                .find(|path| path.is_dir())
        };
        if let Some(site_packages) = site_packages {
            let python_path = std::env::var_os("PYTHONPATH");
            let merged = crate::cli_path::merge_path_env(
                Some(site_packages.as_os_str()),
                python_path.as_deref(),
            );
            vars.insert("PYTHONPATH".into(), merged.to_string_lossy().into_owned());
        }
    }
    if let Some(work) = work {
        crate::agent_runtime_env::reserve_btree_env(&mut vars, work)?;
    }
    Ok(vars)
}

/// Read-only inventory for existing dispatch selectors during the Skills UI transition.
#[derive(Deserialize)]
struct CatalogItem {
    #[serde(flatten)]
    resolution: AskillResolution,
    description: Option<String>,
    tier: String,
}

pub(crate) mod ipc {
    use serde_json::{json, Value};

    #[tauri::command]
    pub async fn skills_list_skills() -> Result<Vec<Value>, super::SkillCommandError> {
        tauri::async_runtime::spawn_blocking(|| -> Result<Vec<Value>, String> {
            #[cfg(test)]
            crate::atomic_file::PathTransactionLease::test_stage(
                &[crate::test_support::absolute_hook_path(
                    std::path::Path::new("/skill_resolver/catalog"),
                )],
                "worker:skills_list_skills",
            );
            let bytes = super::run_askill(&super::skills_root()?, &["list", "--json"], 512 * 1024)?;
            let rows: Vec<super::CatalogItem> = serde_json::from_slice(&bytes)
                .map_err(|_| super::skill_error("askill returned an invalid skill catalog"))?;
            let mut skills = Vec::new();
            for row in rows {
                let skill = row.resolution;
                if super::skill_name(&skill.name).as_deref() != Ok(skill.name.as_str())
                    || !skill.installable
                    || !skill.skill_md.is_absolute()
                {
                    continue;
                }
                skills.push(json!({
                    "id": skill.name,
                    "sourceId": "askill",
                    "name": skill.name,
                    "title": skill.name,
                    "description": row.description,
                    "relPath": format!("skills/{}/SKILL.md", skill.name),
                    "absPath": skill.skill_md,
                    "tier": row.tier,
                    "valid": true,
                    "editable": false,
                    "dirty": false,
                }));
            }
            Ok(skills)
        })
        .await
        .map_err(|error| {
            format!("skills_list_skills_task_failed: {error}; reopen the skill picker and retry")
        })?
        .map_err(super::SkillCommandError::from)
    }
}

#[cfg(test)]
pub(crate) fn write_test_skill(name: &str, content: &str) -> PathBuf {
    let dir = skills_root().unwrap().join("active").join(name);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("SKILL.md");
    fs::write(&path, content).unwrap();
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_worker_yields_and_maps_join_failure() {
        let _home = host_fs::test_home_for_bundle_tests();
        crate::atomic_file::phase08_06::boundary(
            crate::test_support::absolute_hook_path(Path::new("/skill_resolver/catalog")),
            "skills_list_skills",
            async {
                ipc::skills_list_skills()
                    .await
                    .map_err(|error| error.to_string())
            },
        );
    }

    #[cfg(unix)]
    #[test]
    fn catalog_lists_installable_askill_skills_without_creating_state() {
        let _home = host_fs::test_home_for_bundle_tests();
        let home = host_fs::install_root_base().unwrap();
        let package = home.join(".npm-global/lib/node_modules/@staix/agent-skills");
        fs::create_dir_all(package.join("bin")).unwrap();
        fs::write(
            package.join("package.json"),
            br#"{"name":"@staix/agent-skills","bin":{"askill":"bin/askill.ts"}}"#,
        )
        .unwrap();
        fs::write(package.join("bin/askill.ts"), "fixture").unwrap();
        let bun = home.join(".bun/bin/bun");
        fs::create_dir_all(bun.parent().unwrap()).unwrap();
        crate::test_support::write_executable_fixture(&bun, r#"#!/bin/sh
[ "$2" = list ] && [ "$3" = --json ] || exit 1
printf '%s\n' '[{"name":"inbox-process","skillMd":"/fixture/inbox-process/SKILL.md","dir":"/fixture/inbox-process","installable":true,"tier":"core"},{"name":"duplicate","skillMd":"/fixture/duplicate/SKILL.md","dir":"/fixture/duplicate","installable":false,"tier":"core"}]'
"#, 0o700).unwrap();

        let rows = tauri::async_runtime::block_on(ipc::skills_list_skills()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "inbox-process");
        assert_eq!(rows[0]["editable"], false);
        assert!(!skills_root().unwrap().exists());
    }

    #[test]
    fn skill_resolution_error_is_structured_and_legacy_errors_remain_strings() {
        let error = SkillCommandError::from(skill_error("inbox-process is missing"));
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            serde_json::json!({"code": SKILL_RESOLUTION_FAILED, "message": format!("inbox-process is missing; {SKILL_SETUP}")}),
        );
        let legacy = SkillCommandError::from("skill_prompt_required".to_owned());
        assert_eq!(
            serde_json::to_value(legacy).unwrap(),
            "skill_prompt_required"
        );
    }

    #[test]
    fn accepts_portable_names_and_legacy_registry_ids_without_path_traversal() {
        assert_eq!(
            skill_name("maru-builtin::inbox-process").unwrap(),
            "inbox-process"
        );
        for value in [
            "",
            "../outside",
            "..",
            "src::../../x",
            "--help",
            "src::other::name",
        ] {
            assert!(skill_name(value).unwrap_err().contains(SKILL_SETUP));
        }
    }

    #[test]
    fn rejects_missing_invalid_and_mismatched_frontmatter() {
        let _home = host_fs::test_home_for_bundle_tests();
        let name = "inbox-process";
        for (content, cause) in [
            ("# Inbox", "frontmatter_missing"),
            (
                "---\nname: [broken\n---\n# Inbox",
                "frontmatter_yaml_invalid",
            ),
            (
                "---\nname: other\ndescription: Inbox skill\n---\n# Inbox",
                "name_mismatch",
            ),
            (
                "---\nname: inbox-process\n---\n# Inbox",
                "description_required",
            ),
        ] {
            let path = write_test_skill(name, content).canonicalize().unwrap();
            let error = resolve_skill(name).unwrap_err();
            assert!(error.starts_with("skill_frontmatter_invalid: "), "{error}");
            assert!(error.contains(cause), "{error}");
            assert!(error.contains(&path.display().to_string()), "{error}");
            assert!(error.contains(SKILL_SETUP), "{error}");
        }
    }

    #[test]
    fn validates_the_active_file_type_and_read_bound() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("active/inbox-process");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SKILL.md");
        assert!(active_skill(root.path(), "inbox-process")
            .unwrap()
            .is_none());
        fs::create_dir(&path).unwrap();
        assert!(active_skill(root.path(), "inbox-process").is_err());
        fs::remove_dir(&path).unwrap();
        fs::write(&path, vec![b'x'; SKILL_CAP as usize + 1]).unwrap();
        assert!(active_skill(root.path(), "inbox-process").is_err());
        fs::write(&path, "# Inbox").unwrap();
        let (_, content) = resolve_skill_file(root.path(), "inbox-process", || {
            panic!("a contained active skill must not invoke askill")
        })
        .unwrap();
        assert_eq!(content, "# Inbox");
    }

    #[cfg(unix)]
    #[test]
    fn activates_an_external_link_only_when_askill_resolves_the_same_directory() {
        let root = tempfile::tempdir().unwrap();
        let catalog = root.path().join("skills");
        let active = catalog.join("active");
        let package = root.path().join("package/skills/inbox-process");
        fs::create_dir_all(&active).unwrap();
        fs::create_dir_all(&package).unwrap();
        let skill = package.join("SKILL.md");
        fs::write(&skill, "# Inbox").unwrap();
        std::os::unix::fs::symlink(&package, active.join("inbox-process")).unwrap();
        let confirmed = skill.canonicalize().unwrap();
        let (path, _) = resolve_skill_file(&catalog, "inbox-process", || {
            Ok((confirmed.clone(), "# Inbox".into()))
        })
        .unwrap();
        assert_eq!(path, confirmed);
        assert!(resolve_skill_file(&catalog, "inbox-process", || Ok((
            catalog.join("SKILL.md"),
            String::new()
        )))
        .is_err());
    }

    #[test]
    fn validates_the_file_returned_by_askill() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("inbox-process");
        fs::create_dir(&dir).unwrap();
        let skill_md = dir.join("SKILL.md");
        fs::write(&skill_md, "# Inbox").unwrap();
        let report = |name, path: &Path, directory: &Path| {
            serde_json::to_vec(&serde_json::json!({"name":name, "skillMd":path, "dir":directory, "installable":true}))
                .unwrap()
        };
        assert!(
            decode_askill_skill(&report("elsewhere", &skill_md, &dir), "inbox-process").is_err()
        );
        assert!(decode_askill_skill(
            &report("inbox-process", &skill_md, root.path()),
            "inbox-process"
        )
        .is_err());
        assert_eq!(
            decode_askill_skill(&report("inbox-process", &skill_md, &dir), "inbox-process")
                .unwrap()
                .1,
            "# Inbox"
        );
    }
}
