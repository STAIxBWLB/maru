//! Optional local console launch: fixed argv, trusted Bun install, bounded
//! readiness, and a ticket-free direct loopback probe before native navigation.
use crate::command_output::{configure_process_tree, terminate_tree_and_reap, ProcessTree};
use crate::skill_host::fs as host_fs;
use crate::win_process::NoWindow;
use serde::Deserialize;
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc, Mutex, OnceLock, Weak,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};
use tauri::Url;

pub(crate) const ACON_LAUNCH: &str = "acon ui --no-open --json";
pub(crate) const ACON_RESIDENT_ORIGIN: &str = "http://127.0.0.1:8790";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LauncherPreset {
    AconLocal,
    AhubAll,
    AhubWorkspace,
    VmemUi,
}

impl LauncherPreset {
    fn startup_failure(self, operation: &str, error: impl std::fmt::Display) -> String {
        let (tool, package, args) = self.invocation();
        let args = args.join(" ");
        format!("site_launch_failed: {operation} ({tool}): {error}; run `{tool} {args}` in a terminal to diagnose, or update {package} with its owning installer and retry")
    }

    fn invocation(self) -> (&'static str, &'static str, &'static [&'static str]) {
        match self {
            Self::AconLocal => (
                "acon",
                "@staix/agent-console",
                &["ui", "--no-open", "--json"],
            ),
            Self::AhubAll => (
                "ahub",
                "@staix/agent-hub",
                &["ui", "--all", "--no-open", "--json"],
            ),
            Self::AhubWorkspace => ("ahub", "@staix/agent-hub", &["ui", "--no-open", "--json"]),
            Self::VmemUi => ("vmem-ui", "@staix/vault-mem-ui", &["--no-open", "--json"]),
        }
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum SiteLaunchConnection {
    ResidentLoopback {
        origin: String,
        route: Option<String>,
        health_path: String,
        fallback_preset: Option<LauncherPreset>,
    },
    ManagedLauncher {
        preset: LauncherPreset,
        route: Option<String>,
    },
}

const MAX_JSON: usize = 32 * 1024;
const READY_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
static LIVE: AtomicUsize = AtomicUsize::new(0);

fn failure(operation: &str, error: impl std::fmt::Display) -> String {
    format!("site_launch_failed: {operation}: {error}; retry opening the site")
}

fn install_failure(operation: &str, error: impl std::fmt::Display) -> String {
    format!("tool_install_failed: {operation}: {error}; inspect and repair this package with its owning installer, then retry Refresh or opening the site")
}

pub(crate) fn validate_launch(value: &str) -> Result<(), String> {
    match value.trim() {
        ACON_LAUNCH | "acon ui --json" => Ok(()),
        _ => Err("site_launch_not_allowed: use the Agent Console launch option (acon ui --no-open --json), or disable launch and enter an HTTP(S) URL; shell text, custom executables and extra arguments are refused".into()),
    }
}

#[derive(Debug)]
pub(crate) struct TrustedTool {
    pub bun: PathBuf,
    pub entry: PathBuf,
    pub program: PathBuf,
    pub home: PathBuf,
    pub version: String,
    pub ownership: &'static str,
}

pub(crate) fn read_small(path: &Path) -> Result<Vec<u8>, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| install_failure(&format!("inspect {}", path.display()), error))?;
    if !metadata.file_type().is_file() {
        return Err(install_failure(
            "validate installed package metadata",
            format!("{} must be a regular, non-symlink file", path.display()),
        ));
    }
    let file = fs::File::open(path)
        .map_err(|error| install_failure(&format!("read {}", path.display()), error))?;
    let mut bytes = Vec::new();
    file.take((64 * 1024 + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| install_failure(&format!("read {}", path.display()), error))?;
    if bytes.len() > 64 * 1024 {
        return Err(install_failure(
            "validate installed package metadata",
            "package.json exceeds 64 KiB",
        ));
    }
    Ok(bytes)
}

pub(crate) fn verify_permissions(path: &Path, home: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let owner = fs::metadata(home)
            .map_err(|error| install_failure("identify launch home", error))?
            .uid();
        for current in path.ancestors() {
            let metadata = fs::metadata(current).map_err(|error| {
                install_failure(&format!("inspect {}", current.display()), error)
            })?;
            // Homebrew directories may be group-writable under the trusted owner.
            // Executable/package files still refuse group-write, and every path refuses world-write.
            if (metadata.uid() != owner && metadata.uid() != 0)
                || metadata.mode() & 0o002 != 0
                || (!metadata.is_dir() && metadata.mode() & 0o020 != 0)
            {
                return Err(install_failure("validate trusted executable ownership", format!("{} has an untrusted owner, world write permission, or group-writable file; fix ownership/write permissions or install Bun under ~/.bun/bin", current.display())));
            }
            if current == home {
                break;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (path, home);
    }
    Ok(())
}

#[cfg(test)]
fn resolve_console(home: &Path) -> Result<TrustedTool, String> {
    resolve_tool(home, "acon", "@staix/agent-console")
}

/// Resolve the same active executable for inventory and launch. Production
/// follows PATH (then Maru's fixed augmented path); tests can inject PATH.
pub(crate) fn active_program(home: &Path, tool: &str, windows: bool) -> Option<PathBuf> {
    #[cfg(not(any(test, feature = "native-e2e")))]
    if let Some(program) = crate::cli_path::resolve_program(tool) {
        return Some(normalize_windows_program(program, windows));
    }
    active_program_with_path(home, tool, windows, None)
}

fn normalize_windows_program(program: PathBuf, windows: bool) -> PathBuf {
    if windows && program.extension().is_none() {
        let executable = program.with_extension("exe");
        if executable.is_file() {
            return executable;
        }
    }
    program
}

pub(crate) fn active_program_with_path(
    home: &Path,
    tool: &str,
    windows: bool,
    path_env: Option<&OsStr>,
) -> Option<PathBuf> {
    let filename = if windows {
        format!("{tool}.exe")
    } else {
        tool.to_string()
    };
    let aliases = [
        home.join(".local/bin").join(&filename),
        home.join(".bun/bin").join(&filename),
        // agent-suite links each family tool to its shared launcher here. A
        // Finder-launched app has no shell PATH, so check it explicitly.
        home.join(".agenthub/suite/bin").join(&filename),
    ];
    let program = path_env
        .and_then(|path| crate::cli_path::which_in_path(tool, Some(path)).ok())
        .or_else(|| {
            aliases
                .iter()
                .find(|path| path.canonicalize().is_ok_and(|resolved| resolved.is_file()))
                .cloned()
        })
        // Preserve a broken managed alias for inventory ownership and repair
        // diagnostics, but only after every usable candidate was considered.
        .or_else(|| {
            aliases
                .into_iter()
                .find(|path| fs::symlink_metadata(path).is_ok())
        })?;
    Some(normalize_windows_program(program, windows))
}

pub(crate) fn resolve_tool(
    home: &Path,
    tool: &str,
    package_name: &str,
) -> Result<TrustedTool, String> {
    let alias = active_program(home, tool, cfg!(windows)).ok_or_else(|| {
        install_failure(
            "resolve active tool executable",
            format!(
                "{tool} was not found on PATH or in its supported install aliases; install {package_name} with your installer, or run `bun add -g {package_name}` for a Bun-global install"
            ),
        )
    })?;
    resolve_tool_at(home, tool, package_name, &alias)
}

/// Resolves a family tool that ships as one executable and has no npm package.
/// The returned path is the alias: the agent-suite launcher picks the tool by
/// the name it was started with.
pub(crate) fn resolve_executable(home: &Path, tool: &str) -> Result<PathBuf, String> {
    let home = home
        .canonicalize()
        .map_err(|error| install_failure("resolve tool home", error))?;
    let alias = active_program(&home, tool, cfg!(windows)).ok_or_else(|| {
        install_failure(
            "resolve active tool executable",
            format!("{tool} was not found; run `asuite install {tool}`"),
        )
    })?;
    if let Some(parent) = alias.parent() {
        verify_permissions(parent, &home)?;
    }
    let program = alias
        .canonicalize()
        .map_err(|error| install_failure(&format!("resolve trusted {}", alias.display()), error))?;
    verify_permissions(&program, &home)?;
    suite_launcher_program(&home, tool, &alias, &program, cfg!(windows))?;
    Ok(alias)
}

pub(crate) fn resolve_tool_at(
    home: &Path,
    tool: &str,
    package_name: &str,
    alias: &Path,
) -> Result<TrustedTool, String> {
    resolve_tool_at_for_platform(home, tool, package_name, alias, cfg!(windows))
}

pub(crate) fn is_bun_shim(home: &Path, tool: &str, program: &Path, windows: bool) -> bool {
    windows && program == home.join(".bun/bin").join(format!("{tool}.exe"))
}

pub(crate) fn resolve_tool_at_for_platform(
    home: &Path,
    tool: &str,
    package_name: &str,
    alias: &Path,
    windows: bool,
) -> Result<TrustedTool, String> {
    let home = home
        .canonicalize()
        .map_err(|error| install_failure("resolve tool home", error))?;
    if let Some(parent) = alias.parent() {
        verify_permissions(parent, &home)?;
    }
    let program = alias
        .canonicalize()
        .map_err(|error| install_failure(&format!("resolve trusted {}", alias.display()), error))?;
    let shim = is_bun_shim(&home, tool, &program, windows);
    let dot_root = home.join(".local/share/dotfiles/tools").join(tool);
    let current = dot_root.join("current").canonicalize().ok();
    let dot_root = dot_root.canonicalize().ok();
    let releases = home.join(".agenthub/releases").canonicalize().ok();
    let global = home
        .join(".bun/install/global/node_modules")
        .canonicalize()
        .ok();
    let suite = suite_launcher_program(&home, tool, alias, &program, windows)?;
    let (package, ownership, expected_version) = if suite {
        let (package, _) = suite_package(&home, tool, package_name)?.ok_or_else(|| {
            install_failure(
                "locate suite tool package",
                format!("{tool} is linked to the agent-suite launcher, but ~/.agenthub/suite/pkgs/{tool}/current has no {package_name}; repair it with the agent-suite installer"),
            )
        })?;
        (package, "agent-suite", None)
    } else if let (Some(root), Some(current)) = (&dot_root, &current) {
        if program.starts_with(root) {
            if current.parent() != Some(root.as_path()) || !program.starts_with(current) {
                return Err(install_failure("validate dot family activation", "active binary is outside the current version; inspect `dot ai family status` and repair its links"));
            }
            let version = current
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|v| crate::tool_manifest::parse_stable(v).is_some())
                .ok_or_else(|| {
                    install_failure(
                        "validate dot family version",
                        "current does not name an exact version; inspect `dot ai family status`",
                    )
                })?;
            (
                current.join("lib/node_modules").join(package_name),
                "dot-family",
                Some(version.to_string()),
            )
        } else {
            locate_other_package(
                &program,
                package_name,
                tool,
                releases.as_deref(),
                global.as_deref(),
                shim,
            )?
        }
    } else {
        locate_other_package(
            &program,
            package_name,
            tool,
            releases.as_deref(),
            global.as_deref(),
            shim,
        )?
    };
    let package = package
        .canonicalize()
        .map_err(|error| install_failure("resolve installed tool package", error))?;
    let allowed = match ownership {
        "dot-family" => current
            .as_ref()
            .is_some_and(|root| package.starts_with(root)),
        "agent-suite" => home
            .join(".agenthub/suite/pkgs")
            .join(tool)
            .canonicalize()
            .ok()
            .is_some_and(|root| package.starts_with(root)),
        "ahub-upgrade" => {
            releases
                .as_ref()
                .is_some_and(|root| package.starts_with(root))
                || global
                    .as_ref()
                    .is_some_and(|root| package.starts_with(root))
        }
        _ => global
            .as_ref()
            .is_some_and(|root| package.starts_with(root)),
    };
    if !allowed {
        return Err(install_failure(
            "validate tool package location",
            "package resolves outside its owning install root; repair the installer-owned links",
        ));
    }
    verify_permissions(&package, &home)?;
    verify_permissions(&program, &home)?;
    verify_permissions(&package.join("package.json"), &home)?;
    let metadata: serde_json::Value =
        serde_json::from_slice(&read_small(&package.join("package.json"))?)
            .map_err(|error| install_failure("parse installed package.json", error))?;
    if metadata["name"].as_str() != Some(package_name) {
        return Err(install_failure(
            "validate package identity",
            format!("installed package does not name {package_name}"),
        ));
    }
    let version = metadata["version"]
        .as_str()
        .filter(|v| crate::tool_manifest::parse_stable(v).is_some())
        .ok_or_else(|| {
            install_failure(
                "validate package version",
                "installed metadata has no exact stable version; repair the package",
            )
        })?
        .to_string();
    if expected_version.is_some_and(|expected| expected != version) {
        return Err(install_failure(
            "validate dot family version",
            "directory and package version disagree; repair the owning installation",
        ));
    }
    let entry_name = metadata["bin"]
        .get(tool)
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            install_failure(
                "validate package bin manifest",
                format!("missing bin.{tool} entry"),
            )
        })?;
    let entry = package
        .join(entry_name)
        .canonicalize()
        .map_err(|error| install_failure("resolve package bin entry", error))?;
    // The suite launcher dispatches to the package entry by tool name, so the
    // program is the launcher rather than the entry itself.
    if !entry.starts_with(&package) || (!shim && !suite && program != entry) || !entry.is_file() {
        return Err(install_failure(
            "validate trusted package executable",
            format!("{tool} does not match the installed package's contained bin entry"),
        ));
    }
    let bun = trusted_bun(&home, windows)?;
    verify_permissions(&entry, &home)?;
    Ok(TrustedTool {
        bun,
        entry,
        program,
        home,
        version,
        ownership,
    })
}

/// True when `program` (the canonical alias target) is the agent-suite's shared
/// launcher and the suite's own `bin/<tool>` link resolves to that launcher.
/// Ownership is decided from the canonical program, so an alias such as
/// `~/.local/bin/<tool>` linking into `suite/bin/<tool>` is accepted, while
/// any other program inside the suite tree is refused.
fn suite_launcher_program(
    home: &Path,
    tool: &str,
    alias: &Path,
    program: &Path,
    windows: bool,
) -> Result<bool, String> {
    let Ok(suite) = home.join(".agenthub/suite").canonicalize() else {
        return Ok(false);
    };
    if !program.starts_with(&suite) {
        return Ok(false);
    }
    let bin = suite.join("bin");
    let names = if windows {
        vec![format!("{tool}.exe"), tool.to_string()]
    } else {
        vec![tool.to_string()]
    };
    let alias_named = alias
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| names.iter().any(|n| n == name));
    let suite_link_ok = names.iter().any(|name| {
        bin.join(name)
            .canonicalize()
            .is_ok_and(|target| target == program)
    });
    if program != bin.join(".asuite-launcher") || !alias_named || !suite_link_ok {
        return Err(install_failure(
            "validate suite launcher",
            format!("{} is inside the agent-suite tree but is not a suite bin link to its launcher; repair it with the agent-suite installer", program.display()),
        ));
    }
    Ok(true)
}

/// Resolves `~/.agenthub/suite/pkgs/<tool>/current/node_modules/<package>`.
/// Returns `None` when the suite has no `current` link or package for the
/// tool, and refuses a `current` link or package that leaves the tool's tree.
fn suite_package(
    home: &Path,
    tool: &str,
    package_name: &str,
) -> Result<Option<(PathBuf, PathBuf)>, String> {
    let suite = home.join(".agenthub/suite/pkgs").join(tool);
    let current = match suite.join("current").canonicalize() {
        Ok(current) => current,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(install_failure(
                &format!("resolve suite {tool} current link"),
                error,
            ))
        }
    };
    let root = suite
        .canonicalize()
        .map_err(|error| install_failure(&format!("resolve suite {tool} root"), error))?;
    if !current.starts_with(&root) {
        return Err(install_failure(
            &format!("validate suite {tool} current link"),
            format!("target is outside the suite {tool} tree"),
        ));
    }
    match current
        .join("node_modules")
        .join(package_name)
        .canonicalize()
    {
        Ok(package) if package.starts_with(&root) => Ok(Some((package, root))),
        Ok(_) => Err(install_failure(
            &format!("validate suite {tool} package path"),
            format!("package is outside the suite {tool} tree"),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(install_failure(
            &format!("resolve suite {tool} package"),
            error,
        )),
    }
}

fn locate_other_package(
    program: &Path,
    package_name: &str,
    tool: &str,
    releases: Option<&Path>,
    global: Option<&Path>,
    shim: bool,
) -> Result<(PathBuf, &'static str, Option<String>), String> {
    if tool == "ahub" && releases.is_some_and(|root| program.starts_with(root)) {
        for parent in program.ancestors().skip(1).take(6) {
            if !releases.is_some_and(|root| parent.starts_with(root)) {
                break;
            }
            if parent.join("package.json").is_file() {
                return Ok((parent.to_path_buf(), "ahub-upgrade", None));
            }
        }
    }
    if let Some(global) = global.filter(|root| program.starts_with(root) || shim) {
        return Ok((
            global.join(package_name),
            if tool == "ahub" {
                "ahub-upgrade"
            } else {
                "bun-global"
            },
            None,
        ));
    }
    Err(install_failure("identify active tool ownership", format!("{tool} does not match a supported contained package bin: {} is outside installer roots; inspect its owning installer without replacing it", program.display())))
}

fn trusted_bun(home: &Path, windows: bool) -> Result<PathBuf, String> {
    let bin = home.join(".bun/bin");
    let candidates = [
        bin.join(if windows { "bun.exe" } else { "bun" }),
        #[cfg(unix)]
        PathBuf::from("/opt/homebrew/bin/bun"),
        #[cfg(unix)]
        PathBuf::from("/usr/local/bin/bun"),
        #[cfg(unix)]
        PathBuf::from("/usr/bin/bun"),
    ];
    resolve_bun_from(home, &candidates)
}

pub(crate) fn resolve_askill(home: &Path) -> Result<(PathBuf, PathBuf), String> {
    resolve_askill_package(home)
        .map_err(|error| format!("{error}; {}", crate::skill_resolver::SKILL_SETUP))
}

const ASKILL_PACKAGE: &str = "@staix/agent-skills";

fn resolve_askill_package(home: &Path) -> Result<(PathBuf, PathBuf), String> {
    let home = home
        .canonicalize()
        .map_err(|error| install_failure("resolve askill home", error))?;
    if let Some((package, _)) = suite_package(&home, "askill", ASKILL_PACKAGE)? {
        return resolve_askill_entry(&home, &package);
    }
    if let Ok(tool) = resolve_tool(&home, "askill", ASKILL_PACKAGE) {
        return Ok((tool.bun, tool.entry));
    }
    let fnm = home.join(".local/share/fnm");
    let fnm_versions = fnm.join("node-versions");
    let mut roots = vec![
        home.join(".npm-global/lib/node_modules"),
        PathBuf::from("/opt/homebrew/lib/node_modules"),
        PathBuf::from("/usr/local/lib/node_modules"),
    ];
    // Finder does not load fnm's shell setup. Prefer the installer-owned
    // default Node prefix, then honor a PATH prefix only within fnm's store.
    let fnm_default = fnm.join("aliases/default/lib/node_modules");
    let path_root = crate::cli_path::resolve_program("askill").and_then(|alias| {
        alias
            .parent()?
            .parent()
            .map(|prefix| prefix.join("lib/node_modules"))
    });
    for candidate in [Some(fnm_default), path_root].into_iter().flatten() {
        if let Ok(root) = candidate.canonicalize() {
            if root.starts_with(&fnm_versions) {
                roots.insert(0, root);
            }
        }
    }
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|path| path.starts_with(&home))
    {
        roots.push(root.join("npm/node_modules"));
    }
    for root in roots {
        let (Ok(root), Ok(package)) = (
            root.canonicalize(),
            root.join(ASKILL_PACKAGE).canonicalize(),
        ) else {
            continue;
        };
        if package != root.join(ASKILL_PACKAGE) {
            continue;
        }
        return resolve_askill_entry(&home, &package);
    }
    Err(install_failure(
        "locate trusted askill",
        "package is missing from the supported agent-suite and npm install roots",
    ))
}

fn resolve_askill_entry(home: &Path, package: &Path) -> Result<(PathBuf, PathBuf), String> {
    let manifest = package.join("package.json");
    verify_permissions(&manifest, home)?;
    let metadata: serde_json::Value = serde_json::from_slice(&read_small(&manifest)?)
        .map_err(|error| install_failure("parse askill package metadata", error))?;
    if metadata["name"].as_str() != Some(ASKILL_PACKAGE) {
        return Err(install_failure(
            "validate askill identity",
            "package name does not match @staix/agent-skills",
        ));
    }
    let entry = metadata["bin"]["askill"].as_str().ok_or_else(|| {
        install_failure(
            "validate askill entry",
            "package does not define bin.askill",
        )
    })?;
    let entry = package
        .join(entry)
        .canonicalize()
        .map_err(|error| install_failure("resolve askill entry", error))?;
    if !entry.is_file() || !entry.starts_with(package) {
        return Err(install_failure(
            "validate askill entry",
            "entry must be a regular file inside the package",
        ));
    }
    verify_permissions(&entry, home)?;
    Ok((trusted_bun(home, cfg!(windows))?, entry))
}

fn resolve_bun_from(home: &Path, candidates: &[PathBuf]) -> Result<PathBuf, String> {
    let mut problems = Vec::new();
    for candidate in candidates {
        match candidate.canonicalize() {
            Ok(runtime) if runtime.is_file() => match verify_permissions(&runtime, home) {
                Ok(()) => return Ok(runtime),
                Err(error) => problems.push(error),
            },
            Ok(_) => problems.push(format!(
                "{} is not a regular runtime file",
                candidate.display()
            )),
            Err(error) => problems.push(format!("{}: {error}", candidate.display())),
        }
    }
    Err(install_failure(
        "resolve trusted Bun from standard fixed install paths (no PATH search); fix the rejected path ownership/world-write permissions or install Bun under ~/.bun/bin",
        problems.join("; "),
    ))
}

#[derive(Deserialize)]
struct Readiness {
    url: String,
    origin: String,
    pid: u32,
}

fn parse_readiness(preset: LauncherPreset, bytes: &[u8], pid: u32) -> Result<Url, String> {
    if bytes.len() > MAX_JSON {
        return Err(
            preset.startup_failure("read console readiness", "JSON response exceeds 32 KiB")
        );
    }
    let ready: Readiness = serde_json::from_slice(bytes).map_err(|_| {
        preset.startup_failure(
            "parse console readiness",
            "expected one JSON object with url, origin and pid",
        )
    })?;
    let url = Url::parse(&ready.url)
        .map_err(|_| preset.startup_failure("validate console URL", "malformed readiness URL"))?;
    let loopback = url
        .host_str()
        .and_then(|host| {
            host.trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .ok()
        })
        .is_some_and(|address| address.is_loopback());
    if url.scheme() != "http"
        || !loopback
        || url.port().is_none_or(|port| port == 0)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(preset.startup_failure(
            "validate console URL",
            "expected an HTTP literal-loopback URL with a non-default port and no credentials",
        ));
    }
    if ready.origin != url.origin().ascii_serialization() || ready.pid != pid {
        return Err(preset.startup_failure(
            "validate console readiness identity",
            "origin or pid does not match the local launched console",
        ));
    }
    Ok(url)
}

fn probe_error_detail(error: reqwest::Error) -> String {
    let class = if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connection failure"
    } else {
        "request failure"
    };
    let mut detail =
        format!("local console probe {class} within the 2-second probe timeout: {error}");
    let mut source = std::error::Error::source(&error);
    while let Some(cause) = source {
        detail.push_str("; caused by: ");
        detail.push_str(&cause.to_string());
        source = cause.source();
    }
    detail
}

fn probe_origin(url: &Url, preset: LauncherPreset) -> Result<(), String> {
    let client = probe_client(PROBE_TIMEOUT)
        .map_err(|error| preset.startup_failure("prepare loopback readiness probe", error))?;
    let origin = url.origin().ascii_serialization();
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let get = |path: &str| {
        client
            .get(format!("{origin}{path}"))
            .timeout(deadline.saturating_duration_since(Instant::now()))
            .send()
            .map(|response| response.status())
            .map_err(|error| {
                preset.startup_failure("probe local UI origin", probe_error_detail(error))
            })
    };
    let mut status = get("/healthz")?;
    if preset == LauncherPreset::AconLocal && matches!(status.as_u16(), 404 | 405) {
        status = get("/")?;
    }
    if !status.is_success() {
        return Err(preset.startup_failure(
            "probe local UI origin",
            format!("local server returned {status}"),
        ));
    }
    Ok(())
}

struct Permit;
impl Permit {
    fn acquire() -> Result<Self, String> {
        LIVE.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < 12).then_some(n + 1)).map_err(|_| failure("start console", "12 launched consoles are still running; reuse an existing tab or wait for their idle shutdown"))?;
        Ok(Self)
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

struct ConsoleChild {
    child: Child,
    tree: ProcessTree,
    reaped: bool,
    _permit: Permit,
}
impl ConsoleChild {
    fn mark_reaped(&mut self) {
        self.reaped = true;
    }
}

impl Drop for ConsoleChild {
    fn drop(&mut self) {
        if !self.reaped {
            let status = self.child.try_wait().ok().flatten();
            let _ = terminate_tree_and_reap(&mut self.child, &self.tree, status);
        }
    }
}

pub(crate) struct LaunchedSite {
    pub url: Url,
    keep: Option<mpsc::Sender<()>>,
    monitor: Option<JoinHandle<()>>,
    owned: Option<Arc<OwnedConsole>>,
    acon_route: Option<Url>,
}
impl LaunchedSite {
    fn direct(url: Url) -> Self {
        Self {
            url,
            keep: None,
            monitor: None,
            owned: None,
            acon_route: None,
        }
    }

    pub(crate) fn keep_alive(self) -> Result<Option<(Arc<OwnedConsole>, Url)>, String> {
        let mut this = self;
        let Some(owned) = this.owned.take() else {
            return Ok(None);
        };
        this.keep
            .take()
            .ok_or_else(|| failure("retain console", "launch monitor is unavailable"))?
            .send(())
            .map_err(|_| {
                failure(
                    "retain console",
                    "launch monitor stopped before the navigation handoff",
                )
            })?;
        this.monitor.take();
        if let Some(route) = this.acon_route.take() {
            return Ok(Some((owned, route)));
        }
        owned.finish_authentication(true);
        Ok(None)
    }
}

impl OwnedConsole {
    pub(crate) fn finish_authentication(&self, authenticated: bool) {
        let _ = self
            .authentication
            .set(authenticated.then_some(self.session_reuse_until));
    }
}

impl Drop for LaunchedSite {
    fn drop(&mut self) {
        if let Some(keep) = self.keep.take() {
            drop(keep);
            if let Some(monitor) = self.monitor.take() {
                let _ = monitor.join();
            }
        }
    }
}

pub(crate) struct OwnedConsole {
    origin: String,
    // Unset while the exchange is pending, None after an unsuccessful exchange.
    authentication: OnceLock<Option<SystemTime>>,
    session_reuse_until: SystemTime,
    running: AtomicBool,
}

static OWNED_ACON: Mutex<Weak<OwnedConsole>> = Mutex::new(Weak::new());

pub(crate) fn resident_online(origin: &str) -> bool {
    // Native fixtures have their own profile and must never attach to the user's resident tool.
    if cfg!(any(test, feature = "native-e2e")) && origin == ACON_RESIDENT_ORIGIN {
        return false;
    }
    crate::sites::validate_loopback_origin(origin).is_ok()
        && probe_client(Duration::from_millis(300))
            .ok()
            .and_then(|client| client.get(format!("{origin}/healthz")).send().ok())
            .is_some_and(|response| response.status() == reqwest::StatusCode::NO_CONTENT)
}

fn probe_client(timeout: Duration) -> Result<reqwest::blocking::Client, reqwest::Error> {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
}

fn routed_url(origin: &str, route: Option<&str>) -> Result<Url, String> {
    let route = route.unwrap_or("/");
    crate::sites::validate_loopback_origin(origin)?;
    crate::sites::validate_local_route(route)?;
    Url::parse(&format!("{origin}{route}")).map_err(|_| {
        failure(
            "resolve local panel route",
            "correct the connection route in sites.json",
        )
    })
}

pub(crate) fn resolve_site_connection(
    connection: SiteLaunchConnection,
    workspace: Option<&Path>,
    cancelled: &AtomicBool,
) -> Result<LaunchedSite, String> {
    resolve_connection_with(connection, |preset, route| {
        launch_preset(preset, route, workspace, cancelled)
    })
}

fn resolve_connection_with(
    connection: SiteLaunchConnection,
    launch: impl FnOnce(LauncherPreset, Option<&str>) -> Result<LaunchedSite, String>,
) -> Result<LaunchedSite, String> {
    match connection {
        SiteLaunchConnection::ResidentLoopback {
            origin,
            route,
            health_path,
            fallback_preset,
        } => {
            let target = routed_url(&origin, route.as_deref())?;
            if health_path != "/healthz" {
                return Err(failure(
                    "validate resident health path",
                    "set healthPath to /healthz in sites.json",
                ));
            }
            if resident_online(&origin) {
                return Ok(LaunchedSite::direct(target));
            }
            let preset = fallback_preset.ok_or_else(|| {
                failure(
                    "reach resident UI",
                    "start the local server or configure a fallback preset in sites.json",
                )
            })?;
            launch(preset, route.as_deref())
        }
        SiteLaunchConnection::ManagedLauncher { preset, route } => launch(preset, route.as_deref()),
    }
}

pub(crate) fn launch_site(launch: &str, cancelled: &AtomicBool) -> Result<LaunchedSite, String> {
    validate_launch(launch)?;
    resolve_site_connection(
        SiteLaunchConnection::ResidentLoopback {
            origin: ACON_RESIDENT_ORIGIN.into(),
            route: Some("/#/local/inbox".into()),
            health_path: "/healthz".into(),
            fallback_preset: Some(LauncherPreset::AconLocal),
        },
        None,
        cancelled,
    )
}

fn launch_preset(
    preset: LauncherPreset,
    route: Option<&str>,
    workspace: Option<&Path>,
    cancelled: &AtomicBool,
) -> Result<LaunchedSite, String> {
    if let Some(route) = route {
        crate::sites::validate_local_route(route)?;
    }
    let (tool, package, _) = preset.invocation();
    let resolve = || resolve_tool(&host_fs::install_root_base()?, tool, package);
    match preset {
        LauncherPreset::AconLocal => launch_or_reuse_acon(&OWNED_ACON, route, cancelled, resolve),
        LauncherPreset::VmemUi => start_owned(resolve()?, preset, READY_TIMEOUT, cancelled),
        LauncherPreset::AhubAll | LauncherPreset::AhubWorkspace => {
            let workspace = if preset == LauncherPreset::AhubWorkspace {
                let selected = workspace.and_then(Path::to_str).ok_or(
                    "site_launch_workspace_missing: select an available workspace before opening Agent Hub",
                )?;
                Some(crate::vault_list::registered_workspace_root(selected).map_err(|error| {
                    format!("site_launch_workspace_missing: {error}; select a registered workspace and retry")
                })?)
            } else {
                None
            };
            launch_daemon_ticket(&resolve()?, preset, workspace.as_deref(), cancelled)
                .map(LaunchedSite::direct)
        }
    }
}

fn launch_or_reuse_acon(
    cache: &Mutex<Weak<OwnedConsole>>,
    route: Option<&str>,
    cancelled: &AtomicBool,
    resolve: impl FnOnce() -> Result<TrustedTool, String>,
) -> Result<LaunchedSite, String> {
    let deadline = Instant::now() + READY_TIMEOUT + PROBE_TIMEOUT + Duration::from_secs(10);
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err("site_open_cancelled: this tab was closed or superseded; open the site again if needed".into());
        }
        let mut slot = cache
            .lock()
            .map_err(|_| failure("reuse local console", "restart Maru"))?;
        if let Some(current) = slot
            .upgrade()
            .filter(|current| current.running.load(Ordering::Acquire))
        {
            match current.authentication.get() {
                Some(Some(until)) if SystemTime::now() < *until => {
                    return routed_url(&current.origin, route.or(Some("/#/local/inbox")))
                        .map(LaunchedSite::direct);
                }
                None if Instant::now() < deadline => {
                    drop(slot);
                    thread::sleep(Duration::from_millis(25));
                    continue;
                }
                _ => *slot = Weak::new(),
            }
        }
        let mut console = start_owned(
            resolve()?,
            LauncherPreset::AconLocal,
            READY_TIMEOUT,
            cancelled,
        )?;
        if let Some(owned) = &console.owned {
            console.acon_route = Some(routed_url(&owned.origin, route.or(Some("/#/local/inbox")))?);
            *slot = Arc::downgrade(owned);
        }
        return Ok(console);
    }
}

#[derive(Deserialize)]
struct DaemonTicket {
    ok: bool,
    url: String,
    origin: String,
    mode: String,
}

fn launch_daemon_ticket(
    trusted: &TrustedTool,
    preset: LauncherPreset,
    workspace: Option<&Path>,
    cancelled: &AtomicBool,
) -> Result<Url, String> {
    use crate::command_output::{
        run_command_with_timeout_and_limits, CommandTermination, OutputLimits,
    };
    let inspect = match preset {
        LauncherPreset::AhubWorkspace => {
            "check `ahub status` in the selected workspace and retry opening the site"
        }
        _ => "check the dashboard manager with `ahub ui --all` and retry opening the site",
    };
    let refusal = |cause: &str| format!("site_launch_failed: ahub UI: {cause}; {inspect}");
    let upgrade = || {
        "site_launch_failed: ahub UI: this release does not support `ahub ui --no-open --json`; upgrade Agent Hub with its installer and retry opening the site".to_string()
    };
    let cancelled_error = || {
        "site_open_cancelled: this tab was closed or superseded; open the site again if needed"
            .to_string()
    };
    if cancelled.load(Ordering::Acquire) {
        return Err(cancelled_error());
    }
    let directory = if preset == LauncherPreset::AhubWorkspace {
        workspace.filter(|path| path.is_absolute() && path.is_dir()).ok_or(
            "site_launch_workspace_missing: select an available workspace before opening Agent Hub",
        )?
    } else {
        &trusted.home
    };
    let mut command = preset_command(trusted, preset, directory);
    let output = run_command_with_timeout_and_limits(
        &mut command,
        READY_TIMEOUT,
        OutputLimits::new(MAX_JSON, MAX_JSON),
        |_, _| cancelled.load(Ordering::Acquire),
    )
    .map_err(|_| refusal("could not run the trusted binary"))?;
    match output.termination {
        CommandTermination::Aborted => return Err(cancelled_error()),
        CommandTermination::TimedOut => return Err(refusal("ticket request timed out")),
        CommandTermination::Exited => {}
    }
    if !output.status.success() {
        // Recognize the supported CLI diagnostics without returning child output.
        let stderr = String::from_utf8_lossy(&output.stderr);
        if preset == LauncherPreset::AhubWorkspace && stderr.contains("no hub running for ") {
            return Err("site_launch_failed: ahub UI: the workspace hub is stopped; run `ahub up` in the selected workspace, then retry opening the site".into());
        }
        if stderr.lines().any(|line| {
            (line.contains("usage: ahub ui") && !line.contains("--json"))
                || (line.contains("--json")
                    && ["unknown option", "unknown flag", "unknown argument"]
                        .iter()
                        .any(|reason| line.contains(reason)))
        }) {
            return Err(upgrade());
        }
        return Err(refusal("ticket command exited unsuccessfully"));
    }
    if output.stdout_truncated {
        return Err(refusal("JSON response exceeds 32 KiB"));
    }
    let ready: DaemonTicket = serde_json::from_slice(&output.stdout)
        .map_err(|_| refusal("expected JSON with ok, url, origin and mode"))?;
    let expected_mode = if preset == LauncherPreset::AhubAll {
        "manager"
    } else {
        "hub"
    };
    if !ready.ok || ready.mode != expected_mode {
        return Err(refusal("Agent Hub did not issue a UI ticket"));
    }
    let origin = routed_url(&ready.origin, None)
        .map_err(|_| refusal("Agent Hub reported an invalid literal-loopback origin"))?;
    let url =
        Url::parse(&ready.url).map_err(|_| refusal("Agent Hub returned a malformed UI URL"))?;
    if url.origin() != origin.origin() || !url.username().is_empty() || url.password().is_some() {
        return Err(refusal(
            "UI URL did not match the declared literal-loopback origin",
        ));
    }
    let status = probe_client(PROBE_TIMEOUT)
        .map_err(|_| refusal("could not configure the local daemon probe"))?
        .get(origin)
        .send()
        .map_err(|error| {
            refusal(if error.is_timeout() {
                "the local daemon probe timed out"
            } else {
                "the local daemon did not respond"
            })
        })?
        .status();
    if !status.is_success() {
        return Err(refusal("the local daemon refused a direct origin probe"));
    }
    Ok(url)
}

fn preset_command(trusted: &TrustedTool, preset: LauncherPreset, directory: &Path) -> Command {
    let (_, _, argv) = preset.invocation();
    let mut command = Command::new(&trusted.bun);
    command
        .arg(&trusted.entry)
        .args(argv)
        .current_dir(directory)
        .env("PATH", crate::cli_path::augmented_path());
    #[cfg(any(test, feature = "native-e2e"))]
    command
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .env("HOME", &trusted.home)
        .env("USERPROFILE", &trusted.home)
        .env("CODEX_HOME", trusted.home.join(".codex"))
        .env("XDG_CONFIG_HOME", trusted.home.join(".config"))
        .env("AGENTHUB_HOME", trusted.home.join(".agenthub"));
    command
}

#[cfg(test)]
fn start_console(
    trusted: TrustedTool,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<LaunchedSite, String> {
    start_owned(trusted, LauncherPreset::AconLocal, timeout, cancelled)
}

fn start_owned(
    trusted: TrustedTool,
    preset: LauncherPreset,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<LaunchedSite, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err(
            "site_open_cancelled: this tab was closed or superseded; open the site again if needed"
                .into(),
        );
    }
    let permit = Permit::acquire()?;
    let mut command = preset_command(&trusted, preset, &trusted.home);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .no_window();
    configure_process_tree(&mut command);
    // acon 0.2.0 expires the session one hour after ticket exchange. Measure
    // from spawn to leave time for navigation. Use wall time as acon does,
    // so the reuse window also advances while the machine is asleep.
    let session_reuse_until = SystemTime::now() + Duration::from_secs(59 * 60);
    let mut child = command.spawn().map_err(|error| {
        preset.startup_failure(&format!("execute trusted {}", trusted.bun.display()), error)
    })?;
    let tree = ProcessTree::attach(&mut child)
        .map_err(|error| preset.startup_failure("own console process tree", error))?;
    let mut owned = ConsoleChild {
        child,
        tree,
        reaped: false,
        _permit: permit,
    };
    let stdout = owned.child.stdout.take().ok_or_else(|| {
        preset.startup_failure("read console readiness", "stdout pipe unavailable")
    })?;
    let mut stderr = owned.child.stderr.take().ok_or_else(|| {
        preset.startup_failure("read console diagnostics", "stderr pipe unavailable")
    })?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("acon-readiness".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            let result = reader
                .by_ref()
                .take((MAX_JSON + 1) as u64)
                .read_until(b'\n', &mut line)
                .map(|_| line);
            let _ = tx.send(result);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        })
        .map_err(|error| preset.startup_failure("start console output reader", error))?;
    thread::Builder::new()
        .name("acon-diagnostics".into())
        .spawn(move || {
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        })
        .map_err(|error| preset.startup_failure("start console diagnostic drain", error))?;
    let deadline = Instant::now() + timeout;
    let bytes = loop {
        if cancelled.load(Ordering::Acquire) {
            return Err("site_open_cancelled: this tab was closed or superseded; open the site again if needed".into());
        }
        if let Some(status) = owned
            .child
            .try_wait()
            .map_err(|error| preset.startup_failure("check console startup", error))?
        {
            return Err(preset.startup_failure(
                "start console",
                format!("process exited with {status} before readiness"),
            ));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(preset.startup_failure("start console", "readiness deadline expired"));
        }
        match rx.recv_timeout(remaining.min(Duration::from_millis(25))) {
            Ok(result) => {
                break result
                    .map_err(|error| preset.startup_failure("read console readiness", error))?
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(_) => {
                return Err(preset
                    .startup_failure("read console readiness", "output stream ended without JSON"))
            }
        }
    };
    if let Some(status) = owned
        .child
        .try_wait()
        .map_err(|error| preset.startup_failure("check console readiness process", error))?
    {
        return Err(preset.startup_failure(
            "start console",
            format!("process exited with {status} before navigation"),
        ));
    }
    let url = parse_readiness(preset, &bytes, owned.child.id())?;
    // Never consume the one-time URL/ticket. Probe only the declared origin,
    // without redirects or environment proxies, then recheck process status.
    probe_origin(&url, preset)?;
    if owned
        .child
        .try_wait()
        .map_err(|error| preset.startup_failure("check console handoff", error))?
        .is_some()
    {
        return Err(preset.startup_failure("start console", "process exited before navigation"));
    }
    let live = Arc::new(OwnedConsole {
        origin: url.origin().ascii_serialization(),
        authentication: OnceLock::new(),
        session_reuse_until,
        running: AtomicBool::new(true),
    });
    let monitored = Arc::clone(&live);
    let (keep, kept) = mpsc::channel();
    let monitor = thread::Builder::new()
        .name("acon-lifetime".into())
        .spawn(move || {
            if kept.recv().is_ok() && owned.child.wait().is_ok() {
                owned.mark_reaped();
            }
            monitored.running.store(false, Ordering::Release);
        })
        .map_err(|error| preset.startup_failure("start console lifetime monitor", error))?;
    Ok(LaunchedSite {
        url,
        keep: Some(keep),
        monitor: Some(monitor),
        owned: Some(live),
        acon_route: None,
    })
}

#[cfg(test)]
pub(crate) fn windows_shim_fixture() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let bin = root.join(".bun/bin");
    let package = root.join(".bun/install/global/node_modules/@staix/agent-console");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(package.join("bin")).unwrap();
    // These are identity fixtures only; no test executes the fake .exe bytes.
    for (path, bytes) in [
        (bin.join("acon.exe"), "fixed Windows shim"),
        (bin.join("bun.exe"), "fixed Bun runtime"),
        (
            package.join("package.json"),
            r#"{"name":"@staix/agent-console","version":"1.0.0","bin":{"acon":"bin/acon.js"}}"#,
        ),
        (
            package.join("bin/acon.js"),
            "throw new Error('must not execute')",
        ),
    ] {
        fs::write(&path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        }
    }
    home
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_windows_shim_resolves_before_root_check_but_retains_package_guards() {
        let home = windows_shim_fixture();
        let root = home.path().canonicalize().unwrap();
        let alias = root.join(".bun/bin/acon.exe");
        let package = root.join(".bun/install/global/node_modules/@staix/agent-console");
        let resolve =
            || resolve_tool_at_for_platform(&root, "acon", "@staix/agent-console", &alias, true);
        let trusted = resolve().unwrap();
        assert_eq!(trusted.ownership, "bun-global");
        assert_eq!(trusted.program, alias.canonicalize().unwrap());
        assert_eq!(
            trusted.entry,
            package.join("bin/acon.js").canonicalize().unwrap()
        );
        assert!(
            resolve_tool_at_for_platform(&root, "acon", "@staix/agent-console", &alias, false)
                .err()
                .unwrap()
                .contains("outside installer roots")
        );
        fs::write(
            package.join("package.json"),
            r#"{"name":"foreign","version":"1.0.0","bin":{"acon":"bin/acon.js"}}"#,
        )
        .unwrap();
        assert!(resolve()
            .err()
            .unwrap()
            .contains("validate package identity"));
        fs::write(
            package.join("package.json"),
            r#"{"name":"@staix/agent-console","version":"1.0.0","bin":{"acon":"../outside.js"}}"#,
        )
        .unwrap();
        fs::write(
            package.parent().unwrap().join("outside.js"),
            "outside entry",
        )
        .unwrap();
        assert!(resolve().err().unwrap().contains("contained bin entry"));
        let foreign = root.join(".bun/bin/other.exe");
        fs::write(&foreign, "foreign shim").unwrap();
        assert!(resolve_tool_at_for_platform(
            &root,
            "acon",
            "@staix/agent-console",
            &foreign,
            true
        )
        .err()
        .unwrap()
        .contains("outside installer roots"));
    }

    fn readiness(url: &str, origin: &str, pid: u32) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"url":url,"origin":origin,"pid":pid,"plugins":[]}))
            .unwrap()
    }

    #[test]
    fn only_the_two_declared_console_spellings_are_accepted() {
        for valid in [ACON_LAUNCH, "acon ui --json"] {
            validate_launch(valid).unwrap();
        }
        for bad in [
            "sh -c 'acon ui'",
            "/tmp/acon ui --json",
            "acon ui --json; touch /tmp/x",
            "acon ui --json && echo x",
            "acon ui --json --port 1234",
            "acon serve --json",
            "$(acon ui --json)",
        ] {
            let error = validate_launch(bad).unwrap_err();
            assert!(error.contains("site_launch_not_allowed"), "{error}");
            assert!(error.contains("disable launch"), "{error}");
        }
    }

    #[test]
    fn readiness_is_bounded_literal_loopback_and_bound_to_own_origin_and_pid() {
        parse_readiness(
            LauncherPreset::AconLocal,
            &readiness(
                "http://127.0.0.1:43211/#ticket",
                "http://127.0.0.1:43211",
                7,
            ),
            7,
        )
        .unwrap();
        parse_readiness(
            LauncherPreset::AconLocal,
            &readiness("http://[::1]:43211/#ticket", "http://[::1]:43211", 7),
            7,
        )
        .unwrap();
        for bad in [
            "https://127.0.0.1:43211/#secret",
            "http://localhost:43211/#secret",
            "http://127.0.0.1.evil:43211/#secret",
            "http://0.0.0.0:43211/#secret",
            "http://192.0.2.1:43211/#secret",
            "http://user:pass@127.0.0.1:43211/#secret",
            "http://127.0.0.1:0/#secret",
            "file:///tmp/secret",
        ] {
            let error = parse_readiness(
                LauncherPreset::AconLocal,
                &readiness(bad, "http://127.0.0.1:43211", 7),
                7,
            )
            .unwrap_err();
            assert!(
                !error.contains("#secret"),
                "readiness tickets must not reach diagnostics"
            );
            assert!(error.contains("site_launch_failed"));
        }
        assert!(parse_readiness(
            LauncherPreset::AconLocal,
            &readiness("http://127.0.0.1:43211/", "http://127.0.0.1:43212", 7),
            7
        )
        .is_err());
        assert!(parse_readiness(
            LauncherPreset::AconLocal,
            &readiness("http://127.0.0.1:43211/", "http://127.0.0.1:43211", 8),
            7
        )
        .is_err());
        assert!(parse_readiness(LauncherPreset::AconLocal, b"not JSON", 7).is_err());
        assert!(parse_readiness(LauncherPreset::AconLocal, &vec![b' '; MAX_JSON + 1], 7).is_err());
    }

    #[cfg(unix)]
    static OWNED_FIXTURE_LOCK: Mutex<()> = Mutex::new(());

    #[cfg(unix)]
    fn fixture(mode: &str) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join(".bun/bin");
        let package = home
            .path()
            .join(".bun/install/global/node_modules/@staix/agent-console");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(package.join("bin")).unwrap();
        fs::write(
            package.join("package.json"),
            br#"{"name":"@staix/agent-console","version":"0.1.0","bin":{"acon":"bin/acon.js"}}"#,
        )
        .unwrap();
        crate::test_support::write_executable_fixture(
            &bin.join("bun"),
            "#!/bin/sh\nexec \"$@\"\n",
            0o755,
        )
        .unwrap();
        let source = r#"#!/usr/bin/env python3
import http.server, json, os, sys, time
assert sys.argv[1:] == ['ui', '--no-open', '--json']
mode = 'FIXTURE_MODE'
if mode == 'exit': sys.exit(7)
if mode == 'timeout': time.sleep(10); sys.exit(0)
if mode == 'oversize': print('x' * 40000, flush=True); time.sleep(10)
if mode == 'invalid': print('not-json', flush=True); time.sleep(10)
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == '/stop' and mode == 'reuse':
            self.send_response(200)
            self.send_header('Content-Length', '0')
            self.end_headers()
            import threading
            threading.Thread(target=self.server.shutdown).start()
            return
        self.send_response(302 if mode == 'redirect' else (204 if self.path == '/healthz' and mode == 'reuse' else 200))
        self.send_header('Content-Length', '0')
        self.send_header('Content-Security-Policy', "frame-ancestors 'none'")
        if mode == 'redirect': self.send_header('Location', 'http://192.0.2.1/')
        self.end_headers()
    def log_message(self, *args): pass
server = http.server.HTTPServer(('127.0.0.1', 0), Handler)
origin = 'http://127.0.0.1:' + str(server.server_port)
print(json.dumps({'url': origin + '/#one-time-ticket', 'origin': origin, 'pid': os.getpid(), 'plugins': []}), flush=True)
if mode == 'reuse':
    import threading
    timer = threading.Timer(15, server.shutdown)
    timer.daemon = True
    timer.start()
server.serve_forever()
"#.replace("FIXTURE_MODE", mode);
        crate::test_support::write_executable_fixture(&package.join("bin/acon.js"), &source, 0o755)
            .unwrap();
        std::os::unix::fs::symlink(package.join("bin/acon.js"), bin.join("acon")).unwrap();
        home
    }

    fn health_server(status: u16) -> (String, JoinHandle<String>) {
        use std::io::Write;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let worker = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("wait for health probe: {error}"),
                }
            };
            // macOS sockets accepted from a non-blocking listener inherit it,
            // which bypasses the read timeout below and flakes under load.
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
            write!(socket, "HTTP/1.1 {status} Fixture\r\nContent-Length: 0\r\nLocation: /never-follow\r\nConnection: close\r\n\r\n").unwrap();
            line
        });
        (origin, worker)
    }

    fn resident_connection(origin: String) -> SiteLaunchConnection {
        SiteLaunchConnection::ResidentLoopback {
            origin,
            route: Some("/#/local/space".into()),
            health_path: "/healthz".into(),
            fallback_preset: Some(LauncherPreset::AconLocal),
        }
    }

    #[test]
    fn resident_204_opens_the_panel_without_spawning_and_redirect_uses_fallback() {
        let (origin, worker) = health_server(204);
        let resolved = resolve_connection_with(resident_connection(origin.clone()), |_, _| {
            panic!("healthy resident should never spawn")
        })
        .unwrap();
        assert_eq!(resolved.url.as_str(), format!("{origin}/#/local/space"));
        assert_eq!(worker.join().unwrap(), "GET /healthz HTTP/1.1\r\n");

        let (origin, worker) = health_server(302);
        let fallback =
            resolve_connection_with(resident_connection(origin.clone()), |preset, route| {
                assert_eq!(preset, LauncherPreset::AconLocal);
                assert_eq!(route, Some("/#/local/space"));
                Ok(LaunchedSite::direct(routed_url(&origin, route)?))
            })
            .unwrap();
        assert_eq!(fallback.url.as_str(), format!("{origin}/#/local/space"));
        assert_eq!(worker.join().unwrap(), "GET /healthz HTTP/1.1\r\n");
    }

    #[test]
    #[cfg(unix)]
    fn offline_resident_falls_back_to_one_owned_console_and_reuses_its_authenticated_origin() {
        let _serial = OWNED_FIXTURE_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let home = fixture("reuse");
        let cache = Mutex::new(Weak::new());
        let cancelled = AtomicBool::new(false);
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let offline = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let first = resolve_connection_with(resident_connection(offline), |preset, route| {
            assert_eq!(preset, LauncherPreset::AconLocal);
            launch_or_reuse_acon(&cache, route, &cancelled, || resolve_console(home.path()))
        })
        .unwrap();
        let origin = first.url.origin().ascii_serialization();
        assert_eq!(first.url.fragment(), Some("one-time-ticket"));
        let (owned, requested_route) = first.keep_alive().unwrap().unwrap();
        assert_eq!(requested_route.as_str(), format!("{origin}/#/local/space"));
        owned.finish_authentication(true);
        let second = launch_or_reuse_acon(&cache, Some("/#/local/vmem"), &cancelled, || {
            panic!("authenticated console should be reused")
        })
        .unwrap();
        assert_eq!(second.url.as_str(), format!("{origin}/#/local/vmem"));
        stop_owned_fixture(&owned);
    }

    #[test]
    #[cfg(unix)]
    fn expired_or_failed_acon_authentication_replaces_the_live_cache_entry() {
        let _serial = OWNED_FIXTURE_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let home = fixture("reuse");
        let cancelled = AtomicBool::new(false);
        for expired in [true, false] {
            let cache = Mutex::new(Weak::new());
            let launch = || {
                launch_or_reuse_acon(&cache, None, &cancelled, || resolve_console(home.path()))
                    .unwrap()
            };
            let first = launch();
            let (owned, _) = first.keep_alive().unwrap().unwrap();
            if expired {
                // Model expiry without waiting an hour or stopping the child.
                owned.authentication.set(Some(SystemTime::now())).unwrap();
            } else {
                owned.finish_authentication(false);
            }
            let replacement = launch();
            assert_eq!(replacement.url.fragment(), Some("one-time-ticket"));
            assert_ne!(replacement.url.origin().ascii_serialization(), owned.origin);
            assert!(owned.running.load(Ordering::Acquire));
            assert!(probe_client(PROBE_TIMEOUT)
                .unwrap()
                .get(format!("{}/healthz", owned.origin))
                .send()
                .unwrap()
                .status()
                .is_success());
            let (replacement, _) = replacement.keep_alive().unwrap().unwrap();
            assert!(Arc::ptr_eq(
                &cache.lock().unwrap().upgrade().unwrap(),
                &replacement
            ));
            stop_owned_fixture(&replacement);
            stop_owned_fixture(&owned);
        }
    }

    #[cfg(unix)]
    fn stop_owned_fixture(owned: &OwnedConsole) {
        probe_client(Duration::from_secs(2))
            .unwrap()
            .get(format!("{}/stop", owned.origin))
            .send()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while owned.running.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!owned.running.load(Ordering::Acquire));
    }

    #[test]
    #[cfg(unix)]
    fn ahub_presets_use_fixed_argv_and_workspace_and_probe_without_consuming_ticket() {
        let home = fixture("valid");
        let trusted = resolve_console(home.path()).unwrap();
        let workspace = home.path().join("workspace");
        fs::create_dir(&workspace).unwrap();
        let cancel = AtomicBool::new(false);
        for (preset, flags, directory, mode) in [
            (
                LauncherPreset::AhubAll,
                "ui --all --no-open --json",
                home.path(),
                "manager",
            ),
            (
                LauncherPreset::AhubWorkspace,
                "ui --no-open --json",
                workspace.as_path(),
                "hub",
            ),
        ] {
            let (origin, worker) = health_server(204);
            let script = format!(
                r#"#!/bin/sh
[ "$*" = '{flags}' ] && [ "$(basename "$PWD")" = '{}' ] || exit 7
echo '{{"ok":true,"url":"{origin}/#ticket","origin":"{origin}","mode":"{mode}"}}'
"#,
                directory.file_name().unwrap().to_str().unwrap()
            );
            crate::test_support::write_executable_fixture(&trusted.entry, &script, 0o755).unwrap();
            let url = launch_daemon_ticket(&trusted, preset, Some(&workspace), &cancel).unwrap();
            assert_eq!(url.as_str(), format!("{origin}/#ticket"));
            assert_eq!(worker.join().unwrap(), "GET / HTTP/1.1\r\n");
        }
        for (diagnostic, next_step) in [
            ("ahub: usage: ahub ui [--no-open]", "upgrade Agent Hub"),
            (
                "ahub: no hub running for /private/hub (run: ahub up)",
                "run `ahub up` in the selected workspace",
            ),
        ] {
            let script = format!("#!/bin/sh\necho 'http://127.0.0.1:1234/#private-ticket'\necho '{diagnostic}' >&2\nexit 1\n");
            crate::test_support::write_executable_fixture(&trusted.entry, &script, 0o755).unwrap();
            let error = launch_daemon_ticket(
                &trusted,
                LauncherPreset::AhubWorkspace,
                Some(&workspace),
                &cancel,
            )
            .unwrap_err();
            assert!(error.contains(next_step), "{error}");
            assert!(!error.contains("private"), "{error}");
        }

        let (origin, worker) = health_server(503);
        let script = format!("#!/bin/sh\necho '{{\"ok\":true,\"url\":\"{origin}/#private-ticket\",\"origin\":\"{origin}\",\"mode\":\"hub\"}}'\n");
        crate::test_support::write_executable_fixture(&trusted.entry, &script, 0o755).unwrap();
        let error = launch_daemon_ticket(
            &trusted,
            LauncherPreset::AhubWorkspace,
            Some(&workspace),
            &cancel,
        )
        .unwrap_err();
        assert!(error.contains("refused a direct origin probe"), "{error}");
        assert!(error.contains("ahub status"), "{error}");
        assert!(!error.contains("private-ticket"), "{error}");
        worker.join().unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn vmem_ui_owned_preset_uses_its_own_argv_and_readiness_contract() {
        let _serial = OWNED_FIXTURE_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let home = fixture("reuse");
        let trusted = resolve_console(home.path()).unwrap();
        let script = fs::read_to_string(&trusted.entry)
            .unwrap()
            .replace("['ui', '--no-open', '--json']", "['--no-open', '--json']");
        crate::test_support::write_executable_fixture(&trusted.entry, &script, 0o755).unwrap();
        let launched = start_owned(
            trusted,
            LauncherPreset::VmemUi,
            Duration::from_secs(30),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(launched.url.fragment(), Some("one-time-ticket"));
        drop(launched);

        for mode in ["exit", "timeout", "invalid", "redirect"] {
            let home = fixture(mode);
            let trusted = resolve_console(home.path()).unwrap();
            let script = fs::read_to_string(&trusted.entry)
                .unwrap()
                .replace("['ui', '--no-open', '--json']", "['--no-open', '--json']");
            crate::test_support::write_executable_fixture(&trusted.entry, &script, 0o755).unwrap();
            let error = start_owned(
                trusted,
                LauncherPreset::VmemUi,
                if mode == "timeout" {
                    Duration::from_millis(100)
                } else {
                    Duration::from_secs(10)
                },
                &AtomicBool::new(false),
            )
            .err()
            .expect("failed readiness must not open the site");
            assert!(error.contains("vmem-ui --no-open --json"), "{error}");
            assert!(error.contains("@staix/vault-mem-ui"), "{error}");
            assert!(
                !error.contains("acon") && !error.contains("one-time-ticket"),
                "{error}"
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn trusted_install_is_manifest_bound_and_rejects_executable_escape_or_writable_parents() {
        use std::os::unix::fs::PermissionsExt;
        let home = fixture("valid");
        resolve_console(home.path()).unwrap();
        let bin = home.path().join(".bun/bin");
        fs::remove_file(bin.join("acon")).unwrap();
        std::os::unix::fs::symlink("/bin/sh", bin.join("acon")).unwrap();
        assert!(resolve_console(home.path())
            .err()
            .unwrap()
            .contains("does not match"));
        fs::remove_file(bin.join("acon")).unwrap();
        std::os::unix::fs::symlink(
            home.path()
                .join(".bun/install/global/node_modules/@staix/agent-console/bin/acon.js"),
            bin.join("acon"),
        )
        .unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(resolve_console(home.path())
            .err()
            .unwrap()
            .contains("world write"));
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o775)).unwrap();
        resolve_console(home.path()).unwrap();
        let runtime = bin.join("bun");
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o775)).unwrap();
        assert!(verify_permissions(&runtime, home.path())
            .unwrap_err()
            .contains("group-writable file"));
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
        let metadata = home
            .path()
            .join(".bun/install/global/node_modules/@staix/agent-console/package.json");
        fs::remove_file(&metadata).unwrap();
        fs::create_dir(&metadata).unwrap();
        assert!(resolve_console(home.path())
            .err()
            .unwrap()
            .contains("regular, non-symlink file"));
    }

    #[test]
    #[cfg(unix)]
    fn resolves_npm_askill_from_fnm_default_without_an_alias_on_path() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path().canonicalize().unwrap();
        let fnm = home.join(".local/share/fnm");
        let prefix = fnm.join("node-versions/v24.18.1/installation");
        let package = prefix.join("lib/node_modules/@staix/agent-skills");
        fs::create_dir_all(fnm.join("aliases")).unwrap();
        std::os::unix::fs::symlink(&prefix, fnm.join("aliases/default")).unwrap();
        let entry = write_askill_package(&package);
        let bun = home.join(".bun/bin/bun");
        fs::create_dir_all(bun.parent().unwrap()).unwrap();
        crate::test_support::write_executable_fixture(&bun, "#!/bin/sh\nexit 0\n", 0o700).unwrap();
        assert_eq!(resolve_askill(&home).unwrap(), (bun, entry));
    }

    #[cfg(unix)]
    fn write_askill_package(package: &Path) -> PathBuf {
        fs::create_dir_all(package.join("bin")).unwrap();
        fs::write(
            package.join("package.json"),
            br#"{"name":"@staix/agent-skills","bin":{"askill":"bin/askill.ts"}}"#,
        )
        .unwrap();
        let entry = package.join("bin/askill.ts");
        fs::write(&entry, "// askill entry fixture\n").unwrap();
        entry
    }

    #[cfg(unix)]
    fn link_suite_askill(home: &Path, version: &Path) -> PathBuf {
        let suite = home.join(".agenthub/suite/pkgs/askill");
        fs::create_dir_all(&suite).unwrap();
        let entry = write_askill_package(&version.join("node_modules/@staix/agent-skills"));
        std::os::unix::fs::symlink(version, suite.join("current")).unwrap();
        entry
    }

    /// agent-suite layout: `suite/bin/<tool>` -> `suite/bin/.asuite-launcher`,
    /// packages under `suite/pkgs/<tool>/<version>/node_modules/<package>`.
    #[cfg(unix)]
    fn link_suite_vmem(home: &Path, version: &Path) -> (PathBuf, PathBuf) {
        let suite = home.join(".agenthub/suite");
        let bin = suite.join("bin");
        fs::create_dir_all(&bin).unwrap();
        crate::test_support::write_executable_fixture(
            &bin.join(".asuite-launcher"),
            "#!/bin/sh\nexit 0\n",
            0o755,
        )
        .unwrap();
        let alias = bin.join("vmem");
        std::os::unix::fs::symlink(".asuite-launcher", &alias).unwrap();
        let package = version.join("node_modules/@staix/vault-mem");
        fs::create_dir_all(package.join("bin")).unwrap();
        fs::write(
            package.join("package.json"),
            br#"{"name":"@staix/vault-mem","version":"1.0.0","bin":{"vmem":"bin/vmem.ts"}}"#,
        )
        .unwrap();
        fs::write(package.join("bin/vmem.ts"), "// vmem entry fixture\n").unwrap();
        let tool_root = suite.join("pkgs/vmem");
        fs::create_dir_all(&tool_root).unwrap();
        std::os::unix::fs::symlink(version, tool_root.join("current")).unwrap();
        (alias, package.join("bin/vmem.ts"))
    }

    #[test]
    #[cfg(unix)]
    fn resolves_a_family_tool_installed_only_through_agent_suite() {
        let home = fixture("valid");
        let home = home.path().canonicalize().unwrap();
        let (alias, entry) = link_suite_vmem(&home, &home.join(".agenthub/suite/pkgs/vmem/1.0.0"));
        // A Finder-launched app has no shell PATH; the suite bin is an alias.
        assert_eq!(
            active_program_with_path(&home, "vmem", false, Some(OsStr::new(""))),
            Some(alias.clone())
        );
        let trusted = resolve_tool_at(&home, "vmem", "@staix/vault-mem", &alias).unwrap();
        assert_eq!(trusted.ownership, "agent-suite");
        assert_eq!(trusted.entry, entry);
        assert_eq!(
            trusted.program,
            home.join(".agenthub/suite/bin/.asuite-launcher")
        );
        assert_eq!(trusted.version, "1.0.0");
    }

    #[test]
    #[cfg(unix)]
    fn refuses_a_suite_current_link_outside_the_tool_tree() {
        let home = fixture("valid");
        let home = home.path().canonicalize().unwrap();
        let (alias, _) = link_suite_vmem(&home, &home.join("unrelated-package"));
        let error = resolve_tool_at(&home, "vmem", "@staix/vault-mem", &alias).unwrap_err();
        assert!(
            error.contains("validate suite vmem current link"),
            "{error}"
        );
        assert!(error.contains("outside the suite vmem tree"), "{error}");
    }

    #[test]
    #[cfg(unix)]
    fn refuses_a_suite_package_symlink_outside_the_tool_tree() {
        let home = fixture("valid");
        let home = home.path().canonicalize().unwrap();
        let outside = home.join("outside-vault-mem");
        let (alias, _) = link_suite_vmem(&home, &outside);
        let version = home.join(".agenthub/suite/pkgs/vmem/1.0.0/node_modules/@staix");
        fs::create_dir_all(&version).unwrap();
        std::os::unix::fs::symlink(
            outside.join("node_modules/@staix/vault-mem"),
            version.join("vault-mem"),
        )
        .unwrap();
        let current = home.join(".agenthub/suite/pkgs/vmem/current");
        fs::remove_file(&current).unwrap();
        std::os::unix::fs::symlink(home.join(".agenthub/suite/pkgs/vmem/1.0.0"), &current).unwrap();
        let error = resolve_tool_at(&home, "vmem", "@staix/vault-mem", &alias).unwrap_err();
        assert!(
            error.contains("validate suite vmem package path"),
            "{error}"
        );
        assert!(
            error.contains("package is outside the suite vmem tree"),
            "{error}"
        );
    }

    #[test]
    #[cfg(unix)]
    fn resolves_a_suite_tool_through_a_local_bin_link_to_the_suite_bin() {
        let home = fixture("valid");
        let home = home.path().canonicalize().unwrap();
        let (suite_alias, entry) =
            link_suite_vmem(&home, &home.join(".agenthub/suite/pkgs/vmem/1.0.0"));
        let local = home.join(".local/bin");
        fs::create_dir_all(&local).unwrap();
        let _ = fs::remove_file(local.join("vmem"));
        std::os::unix::fs::symlink(&suite_alias, local.join("vmem")).unwrap();
        // The owner's real layout: ~/.local/bin/vmem is found first.
        let alias = active_program_with_path(&home, "vmem", false, Some(OsStr::new(""))).unwrap();
        assert_eq!(alias, local.join("vmem"));
        let trusted = resolve_tool_at(&home, "vmem", "@staix/vault-mem", &alias).unwrap();
        assert_eq!(trusted.ownership, "agent-suite");
        assert_eq!(trusted.entry, entry);
        assert_eq!(
            trusted.program,
            home.join(".agenthub/suite/bin/.asuite-launcher")
        );
    }

    #[test]
    #[cfg(unix)]
    fn refuses_a_launcher_link_whose_alias_names_another_tool() {
        let home = fixture("valid");
        let home = home.path().canonicalize().unwrap();
        let (suite_alias, _) =
            link_suite_vmem(&home, &home.join(".agenthub/suite/pkgs/vmem/1.0.0"));
        let local = home.join(".local/bin");
        fs::create_dir_all(&local).unwrap();
        let wrong = local.join("not-vmem");
        std::os::unix::fs::symlink(&suite_alias, &wrong).unwrap();
        let error = resolve_tool_at(&home, "vmem", "@staix/vault-mem", &wrong).unwrap_err();
        assert!(error.contains("validate suite launcher"), "{error}");
    }

    #[test]
    #[cfg(unix)]
    fn refuses_a_suite_tree_program_that_is_not_the_launcher() {
        let home = fixture("valid");
        let home = home.path().canonicalize().unwrap();
        let (_, entry) = link_suite_vmem(&home, &home.join(".agenthub/suite/pkgs/vmem/1.0.0"));
        let error = resolve_tool_at(&home, "vmem", "@staix/vault-mem", &entry).unwrap_err();
        assert!(error.contains("validate suite launcher"), "{error}");
    }

    #[test]
    #[cfg(unix)]
    fn resolves_suite_askill_from_current_version() {
        let home = fixture("valid");
        let home = home.path().canonicalize().unwrap();
        let entry = link_suite_askill(&home, &home.join(".agenthub/suite/pkgs/askill/1.0.0"));
        assert_eq!(
            resolve_askill(&home).unwrap(),
            (home.join(".bun/bin/bun"), entry)
        );
    }

    #[test]
    #[cfg(unix)]
    fn refuses_suite_askill_when_current_escapes_its_tree() {
        let home = fixture("valid");
        let home = home.path().canonicalize().unwrap();
        link_suite_askill(&home, &home.join("unrelated-package"));
        let error = resolve_askill(&home).unwrap_err();
        assert!(error.contains("outside the suite askill tree"), "{error}");
    }

    #[test]
    #[cfg(unix)]
    fn prefers_suite_askill_over_npm_package() {
        let home = fixture("valid");
        let home = home.path().canonicalize().unwrap();
        write_askill_package(&home.join(".npm-global/lib/node_modules/@staix/agent-skills"));
        let entry = link_suite_askill(&home, &home.join(".agenthub/suite/pkgs/askill/1.0.0"));
        assert_eq!(resolve_askill(&home).unwrap().1, entry);
    }

    #[test]
    #[cfg(unix)]
    fn active_console_resolution_follows_path_order_and_skips_dangling_local_alias() {
        let home = fixture("valid");
        let root = home.path();
        let dot_root = root.join(".local/share/dotfiles/tools/acon");
        let dot_version = dot_root.join("1.0.0");
        let dot_package = dot_version.join("lib/node_modules/@staix/agent-console");
        fs::create_dir_all(dot_package.join("bin")).unwrap();
        fs::write(
            dot_package.join("package.json"),
            br#"{"name":"@staix/agent-console","version":"1.0.0","bin":{"acon":"bin/acon.js"}}"#,
        )
        .unwrap();
        crate::test_support::write_executable_fixture(
            &dot_package.join("bin/acon.js"),
            "// dot-family fixture\n",
            0o755,
        )
        .unwrap();
        fs::create_dir_all(dot_version.join("bin")).unwrap();
        std::os::unix::fs::symlink(
            dot_package.join("bin/acon.js"),
            dot_version.join("bin/acon"),
        )
        .unwrap();
        fs::create_dir_all(root.join(".local/bin")).unwrap();
        std::os::unix::fs::symlink("1.0.0", dot_root.join("current")).unwrap();
        std::os::unix::fs::symlink(
            dot_root.join("current/bin/acon"),
            root.join(".local/bin/acon"),
        )
        .unwrap();

        let local_bin = root.join(".local/bin");
        let bun_bin = root.join(".bun/bin");
        let local_first = std::env::join_paths([&local_bin, &bun_bin]).unwrap();
        let selected = active_program_with_path(root, "acon", false, Some(&local_first)).unwrap();
        assert_eq!(selected, local_bin.join("acon"));
        let trusted = resolve_tool_at(root, "acon", "@staix/agent-console", &selected).unwrap();
        assert_eq!(trusted.version, "1.0.0");

        let bun_first = std::env::join_paths([&bun_bin, &local_bin]).unwrap();
        let selected = active_program_with_path(root, "acon", false, Some(&bun_first)).unwrap();
        assert_eq!(selected, bun_bin.join("acon"));
        let trusted = resolve_tool_at(root, "acon", "@staix/agent-console", &selected).unwrap();
        assert_eq!(trusted.version, "0.1.0");

        fs::remove_file(local_bin.join("acon")).unwrap();
        std::os::unix::fs::symlink(root.join("missing/acon"), local_bin.join("acon")).unwrap();
        let selected = active_program_with_path(root, "acon", false, Some(&local_first)).unwrap();
        assert_eq!(selected, bun_bin.join("acon"));
        assert_eq!(
            resolve_tool_at(root, "acon", "@staix/agent-console", &selected)
                .unwrap()
                .version,
            "0.1.0"
        );
    }

    #[test]
    #[cfg(unix)]
    fn active_console_preserves_a_dangling_alias_when_no_valid_candidate_exists() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let alias = root.join(".local/bin/acon");
        fs::create_dir_all(alias.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("../share/dotfiles/tools/acon/current/bin/acon", &alias)
            .unwrap();
        let path = std::env::join_paths([alias.parent().unwrap()]).unwrap();
        assert_eq!(
            active_program_with_path(root, "acon", false, Some(&path)),
            Some(alias)
        );
        assert!(resolve_console(root).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn windows_path_resolution_prefers_existing_exe_over_extensionless_match() {
        use std::os::unix::fs::PermissionsExt;

        let home = windows_shim_fixture();
        let root = home.path().canonicalize().unwrap();
        let bin = root.join(".bun/bin");
        let bare = bin.join("acon");
        fs::write(&bare, "extensionless Windows-shaped candidate").unwrap();
        fs::set_permissions(&bare, fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths([&bin]).unwrap();

        let selected = active_program_with_path(&root, "acon", true, Some(&path)).unwrap();

        assert_eq!(selected, bin.join("acon.exe"));
        let trusted =
            resolve_tool_at_for_platform(&root, "acon", "@staix/agent-console", &selected, true)
                .unwrap();
        assert_eq!(trusted.program, bin.join("acon.exe"));
        assert_eq!(trusted.ownership, "bun-global");
    }

    #[test]
    #[cfg(unix)]
    fn console_probe_diagnostics_keep_connection_and_timeout_classes() {
        use std::net::TcpListener;

        let refused = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let refused_addr = refused.local_addr().unwrap();
        drop(refused);
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(PROBE_TIMEOUT)
            .build()
            .unwrap();
        let refused_error = client
            .get(format!("http://{refused_addr}/"))
            .send()
            .unwrap_err();
        assert!(refused_error.is_connect());
        let detail = probe_error_detail(refused_error);
        assert!(detail.contains("connection failure"), "{detail}");
        assert!(detail.to_ascii_lowercase().contains("refused"), "{detail}");

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(PROBE_TIMEOUT + Duration::from_millis(250));
        });
        let timeout_error = client.get(format!("http://{address}/")).send().unwrap_err();
        server.join().unwrap();
        assert!(timeout_error.is_timeout());
        let detail = probe_error_detail(timeout_error);
        assert!(detail.contains("probe timeout"), "{detail}");
        assert!(detail.contains("timeout"), "{detail}");
    }

    #[test]
    #[cfg(unix)]
    fn runtime_resolution_can_skip_absent_home_bun_without_searching_workspace_path() {
        let home = fixture("valid");
        let expected = home.path().join(".bun/bin/bun").canonicalize().unwrap();
        let selected = resolve_bun_from(
            home.path(),
            &[home.path().join("missing-runtime"), expected.clone()],
        )
        .unwrap();
        assert_eq!(selected, expected);
    }

    #[test]
    fn absent_console_reports_install_command_without_creating_installation_state() {
        let home = tempfile::tempdir().unwrap();
        let error = resolve_console(home.path()).err().unwrap();
        assert!(error.contains("bun add -g @staix/agent-console"));
        assert!(!home.path().join(".bun").exists());
    }

    #[test]
    #[cfg(unix)]
    fn readiness_works_while_console_is_resident_and_failures_do_not_handoff_a_url() {
        let _serial = OWNED_FIXTURE_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let cancel = AtomicBool::new(false);
        let home = fixture("valid");
        let before = LIVE.load(Ordering::Acquire);
        // This test covers readiness/lifetime, not the production startup SLA.
        // Its cold Python/http.server fixture can take longer on a busy runner.
        // Keep READY_TIMEOUT and the intentional timeout case below unchanged.
        let console = start_console(
            resolve_console(home.path()).unwrap(),
            Duration::from_secs(30),
            &cancel,
        )
        .unwrap();
        assert!(console.url.fragment().unwrap().contains("one-time-ticket"));
        assert_eq!(LIVE.load(Ordering::Acquire), before + 1);
        // Drop before keep_alive cancels/reaps only this owned console.
        drop(console);
        assert_eq!(LIVE.load(Ordering::Acquire), before);
        for mode in ["exit", "timeout", "invalid", "oversize", "redirect"] {
            let home = fixture(mode);
            let result = start_console(
                resolve_console(home.path()).unwrap(),
                if mode == "timeout" {
                    Duration::from_millis(100)
                } else {
                    Duration::from_secs(5)
                },
                &cancel,
            );
            assert!(
                result.is_err(),
                "{mode} must not produce a navigation handoff"
            );
            assert_eq!(LIVE.load(Ordering::Acquire), before);
        }
        let home = fixture("timeout");
        let cancelled = AtomicBool::new(true);
        assert!(start_console(
            resolve_console(home.path()).unwrap(),
            Duration::from_secs(5),
            &cancelled
        )
        .err()
        .unwrap()
        .contains("site_open_cancelled"));
        assert_eq!(LIVE.load(Ordering::Acquire), before);
    }
}
