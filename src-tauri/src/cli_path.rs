use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Locations to probe in addition to the inherited PATH. macOS GUI apps
/// launched from Finder receive a sparse PATH, so CLIs installed by Homebrew,
/// user package managers, or app bundles may be invisible without this.
pub fn extra_path_dirs() -> Vec<PathBuf> {
    let mut out = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/Applications/cmux.app/Contents/Resources/bin"),
    ];
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        out.push(home.join(".local/bin"));
        out.push(home.join(".bun/bin"));
        out.push(home.join(".kimi-code/bin"));
        out.push(home.join(".npm-global/bin"));
        out.push(home.join(".local/share/fnm/aliases/default/bin"));
        out.push(home.join("go/bin"));
        out.push(home.join(".cargo/bin"));
        out.push(home.join(".nvm/versions/node/current/bin"));
    }
    out.push(PathBuf::from("/opt/homebrew/lib/node_modules/.bin"));
    out.push(PathBuf::from("/usr/local/lib/node_modules/.bin"));
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
            out.push(appdata.join("npm")); // npm global installs on Windows
        }
        if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            out.push(home.join(".cargo").join("bin"));
            out.push(
                home.join("AppData")
                    .join("Local")
                    .join("Microsoft")
                    .join("WindowsApps"),
            );
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    static FIXTURE_PATH_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_fixture_path_dir<T>(dir: PathBuf, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<PathBuf>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = FIXTURE_PATH_DIR.replace(self.0.take());
        }
    }

    let _restore = Restore(FIXTURE_PATH_DIR.replace(Some(dir)));
    run()
}

pub fn augmented_path() -> OsString {
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let extras = extra_path_dirs();
    #[cfg(test)]
    let extras = extras
        .into_iter()
        .chain(FIXTURE_PATH_DIR.with_borrow(Clone::clone));
    let mut paths: Vec<PathBuf> = std::env::split_paths(&existing).collect();
    for dir in extras {
        if !paths.iter().any(|p| p == &dir) {
            paths.push(dir);
        }
    }
    std::env::join_paths(paths).unwrap_or(existing)
}

pub fn merge_path_env(primary: Option<&OsStr>, fallback: Option<&OsStr>) -> OsString {
    let mut paths = Vec::<PathBuf>::new();
    for value in [primary, fallback].into_iter().flatten() {
        for path in std::env::split_paths(value) {
            if !paths.iter().any(|existing| existing == &path) {
                paths.push(path);
            }
        }
    }
    std::env::join_paths(paths).unwrap_or_else(|_| {
        primary
            .or(fallback)
            .map(OsStr::to_os_string)
            .unwrap_or_default()
    })
}

pub fn resolve_program(program: &str) -> Option<PathBuf> {
    let trimmed = program.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = PathBuf::from(trimmed);
    if trimmed.contains(std::path::MAIN_SEPARATOR) || candidate.is_absolute() {
        return is_executable(&candidate).then_some(candidate);
    }
    which_in_path(trimmed, std::env::var_os("PATH").as_deref())
        .or_else(|_| which_in_path(trimmed, Some(&augmented_path())))
        .ok()
}

/// Command names of the HWP engine (STAIxBWLB/agent-hwp), in lookup order.
/// `ahwp` is the engine's own name. `hwp` is the compatibility name every 1.x
/// release still ships and 2.0.0 removes, so it is only a fallback.
pub const HWP_ENGINE_NAMES: [&str; 2] = ["ahwp", "hwp"];

/// Every installed HWP engine on the (augmented) PATH, `ahwp` before `hwp`,
/// without duplicates. Callers that check versions walk the whole list.
pub fn hwp_engine_candidates() -> Vec<PathBuf> {
    engine_candidates_with(resolve_program)
}

/// `hwp_engine_candidates` over one explicit PATH value and nothing else, so
/// tests never read or change the process PATH.
#[cfg(test)]
pub fn hwp_engine_candidates_in(path_env: &OsStr) -> Vec<PathBuf> {
    engine_candidates_with(|name| which_in_path(name, Some(path_env)).ok())
}

/// The HWP engine to spawn: `ahwp`, else the 1.x `hwp` compatibility name.
pub fn resolve_hwp_engine() -> Option<PathBuf> {
    hwp_engine_candidates().into_iter().next()
}

fn engine_candidates_with(resolve: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for name in HWP_ENGINE_NAMES {
        if let Some(path) = resolve(name) {
            if !found.contains(&path) {
                found.push(path);
            }
        }
    }
    found
}

pub fn which_in_path(program: &str, path_env: Option<&OsStr>) -> Result<PathBuf, std::io::Error> {
    let Some(path_env) = path_env else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "PATH unavailable",
        ));
    };
    for dir in std::env::split_paths(path_env) {
        if let Some(found) = probe_in_dir(&dir, program) {
            return Ok(found);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("{program} not found"),
    ))
}

#[cfg(not(windows))]
fn probe_in_dir(dir: &Path, program: &str) -> Option<PathBuf> {
    let candidate = dir.join(program);
    is_executable(&candidate).then_some(candidate)
}

/// On Windows a bare command name (e.g. `claude`) resolves to `claude.exe` /
/// `claude.cmd`. Try the literal name first, then append each PATHEXT extension
/// when the command has no extension of its own (matches Warp's resolver).
#[cfg(windows)]
fn probe_in_dir(dir: &Path, program: &str) -> Option<PathBuf> {
    let direct = dir.join(program);
    if is_executable(&direct) {
        return Some(direct);
    }
    if Path::new(program).extension().is_none() {
        for ext in windows_path_extensions() {
            let candidate = dir.join(format!("{program}{ext}"));
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(windows)]
fn windows_path_extensions() -> Vec<String> {
    std::env::var_os("PATHEXT")
        .map(|value| {
            value
                .to_string_lossy()
                .split(';')
                .map(str::trim)
                .filter(|ext| !ext.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|exts| !exts.is_empty())
        .unwrap_or_else(|| {
            [".COM", ".EXE", ".BAT", ".CMD"]
                .iter()
                .map(|ext| ext.to_string())
                .collect()
        })
}

#[cfg(unix)]
pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_file() && (meta.permissions().mode() & 0o111) != 0,
        Err(_) => false,
    }
}

/// Mirrors how `std::process::Command` spawns a path on Windows: it first
/// tries `<path>.exe`, then the path itself, which only runs with an
/// executable extension `Command` can spawn (PATHEXT may also list scripts
/// such as `.js` that it cannot). An extensionless npm shell shim is not.
#[cfg(windows)]
pub fn is_executable(path: &Path) -> bool {
    let text = path.as_os_str().to_string_lossy();
    if !text.to_ascii_lowercase().ends_with(".exe") && Path::new(&format!("{text}.exe")).is_file() {
        return true;
    }
    path.is_file()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ["exe", "com", "bat", "cmd"]
                    .iter()
                    .any(|spawnable| spawnable.eq_ignore_ascii_case(ext))
            })
}

#[cfg(not(any(unix, windows)))]
pub fn is_executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A resolver over a fixed set of installed names, as if on PATH.
    fn installed(
        names: &'static [(&'static str, &'static str)],
    ) -> impl Fn(&str) -> Option<PathBuf> {
        move |name| {
            names
                .iter()
                .find(|(installed, _)| *installed == name)
                .map(|(_, path)| PathBuf::from(path))
        }
    }

    #[test]
    fn hwp_engine_prefers_ahwp_and_falls_back_to_the_1x_hwp_name() {
        // 2.0.0 and later: only `ahwp` exists.
        assert_eq!(
            engine_candidates_with(installed(&[("ahwp", "/bin/ahwp")])),
            vec![PathBuf::from("/bin/ahwp")]
        );
        // A 1.x install ships both names: `ahwp` comes first.
        assert_eq!(
            engine_candidates_with(installed(&[("hwp", "/bin/hwp"), ("ahwp", "/bin/ahwp")])),
            vec![PathBuf::from("/bin/ahwp"), PathBuf::from("/bin/hwp")]
        );
        // A release before the rename: only `hwp`.
        assert_eq!(
            engine_candidates_with(installed(&[("hwp", "/bin/hwp")])),
            vec![PathBuf::from("/bin/hwp")]
        );
        // One file reached by both names is offered once.
        assert_eq!(
            engine_candidates_with(installed(&[
                ("hwp", "/bin/engine"),
                ("ahwp", "/bin/engine")
            ])),
            vec![PathBuf::from("/bin/engine")]
        );
        assert!(engine_candidates_with(installed(&[])).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn hwp_engine_resolves_an_ahwp_only_install_on_path() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("ahwp");
        crate::test_support::write_executable_fixture(&bin, "#!/bin/sh\nexit 0\n", 0o755).unwrap();
        let path_env = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(hwp_engine_candidates_in(&path_env), vec![bin]);
    }

    #[cfg(unix)]
    #[test]
    fn resolves_executable_from_supplied_path() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("sample-cli");
        crate::test_support::write_executable_fixture(&bin, "#!/bin/sh\nexit 0\n", 0o755).unwrap();

        let path_env = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(which_in_path("sample-cli", Some(&path_env)).unwrap(), bin);
    }

    #[test]
    fn augmented_path_includes_common_cli_dirs() {
        let augmented = augmented_path();
        let paths: Vec<PathBuf> = std::env::split_paths(&augmented).collect();
        assert!(paths.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert!(paths.contains(&PathBuf::from(
            "/Applications/cmux.app/Contents/Resources/bin"
        )));
        assert!(paths.contains(&PathBuf::from("/opt/homebrew/lib/node_modules/.bin")));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            assert!(paths.contains(&home.join(".local/share/fnm/aliases/default/bin")));
            assert!(paths.contains(&home.join(".kimi-code/bin")));
        }
    }

    #[test]
    fn merge_path_env_keeps_primary_before_fallback_and_dedupes() {
        let primary =
            std::env::join_paths([PathBuf::from("/custom/bin"), PathBuf::from("/bin")]).unwrap();
        let fallback =
            std::env::join_paths([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]).unwrap();
        let merged = merge_path_env(Some(primary.as_os_str()), Some(fallback.as_os_str()));
        let paths: Vec<PathBuf> = std::env::split_paths(&merged).collect();
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/custom/bin"),
                PathBuf::from("/bin"),
                PathBuf::from("/usr/bin"),
            ]
        );
    }
}
