use std::path::{Path, PathBuf};

use crate::paths::require_absolute;

#[cfg(test)]
use std::sync::{Mutex, MutexGuard, OnceLock};

pub fn home_dir() -> Result<PathBuf, String> {
    if let Some(home) = crate::paths::native_e2e_dir_override(crate::paths::NATIVE_E2E_HOME_VAR)? {
        return Ok(home);
    }
    dirs::home_dir().ok_or_else(|| "Cannot resolve home directory".to_string())
}

pub fn maru_home() -> Result<PathBuf, String> {
    // The final value is validated on every return path, including the
    // test-override branch (D-08/D-09): a relative base would silently
    // materialize directory trees in the process cwd.
    let base = if let Some(path) = test_maru_home_override() {
        path.join(".maru")
    } else {
        home_dir()?.join(".maru")
    };
    require_absolute(base)
}

#[cfg(test)]
pub fn skills_root() -> Result<PathBuf, String> {
    Ok(maru_home()?.join("skills"))
}

/// Base directory under which tool install roots (`~/.claude`, `~/.codex`)
/// resolve. In production this is the real home; under tests it follows the
/// `MARU_TEST_HOME` override so installs stay sandboxed.
pub fn install_root_base() -> Result<PathBuf, String> {
    // Same absolute-base guard as maru_home() — covers both the test-override
    // and the production branch (D-08/D-09, Pitfall 6).
    let base = match test_maru_home_override() {
        Some(path) => path,
        None => home_dir()?,
    };
    require_absolute(base)
}

pub fn expand_tilde(input: &str) -> PathBuf {
    let trimmed = input.trim();
    if trimmed == "~" {
        return home_dir().unwrap_or_else(|_| PathBuf::from(trimmed));
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home_dir()
            .map(|home| home.join(rest))
            .unwrap_or_else(|_| PathBuf::from(trimmed));
    }
    PathBuf::from(trimmed)
}

pub fn display_path(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

pub fn ensure_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path)
        .map_err(|err| format!("Cannot create {}: {err}", display_path(path)))
}

#[cfg(test)]
pub(crate) fn test_maru_home_override() -> Option<PathBuf> {
    std::env::var_os("MARU_TEST_HOME").map(PathBuf::from)
}

#[cfg(test)]
static MARU_TEST_HOME_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

#[cfg(test)]
pub(crate) fn test_maru_home_lock() -> MutexGuard<'static, ()> {
    MARU_TEST_HOME_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(not(test))]
pub(crate) fn test_maru_home_override() -> Option<PathBuf> {
    None
}

/// Shared test fixture: sandbox MARU_TEST_HOME into a TempDir, holding the
/// process-global home lock until dropped. The guard must drop last so the
/// environment override cannot leak to sibling tests.
#[cfg(test)]
pub(crate) struct BundleTestHome {
    _dir: tempfile::TempDir,
    previous: Option<std::ffi::OsString>,
    _guard: MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for BundleTestHome {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.as_ref() {
            std::env::set_var("MARU_TEST_HOME", previous);
        } else {
            std::env::remove_var("MARU_TEST_HOME");
        }
    }
}

#[cfg(test)]
pub(crate) fn test_home_for_bundle_tests() -> BundleTestHome {
    let guard = test_maru_home_lock();
    let dir = tempfile::TempDir::new().unwrap();
    let previous = std::env::var_os("MARU_TEST_HOME");
    std::env::set_var("MARU_TEST_HOME", dir.path());
    BundleTestHome {
        _dir: dir,
        previous,
        _guard: guard,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(feature = "native-e2e"))]
    fn phase08_01_normal_build_ignores_native_home_override() {
        let _guard = test_maru_home_lock();
        let previous = std::env::var_os(crate::paths::NATIVE_E2E_HOME_VAR);
        std::env::set_var(crate::paths::NATIVE_E2E_HOME_VAR, "relative-native-home");
        let result = home_dir();
        if let Some(previous) = previous {
            std::env::set_var(crate::paths::NATIVE_E2E_HOME_VAR, previous);
        } else {
            std::env::remove_var(crate::paths::NATIVE_E2E_HOME_VAR);
        }
        assert_eq!(result.unwrap(), dirs::home_dir().unwrap());
        assert!(!Path::new("relative-native-home").exists());
    }

    #[test]
    fn maru_home_rejects_relative_test_home() {
        // SCAN-04: a non-absolute home base must fail loudly via Err on every
        // return path — a relative base otherwise materializes directory
        // trees in the process cwd (the stray `Users/` incident class).
        let _guard = test_maru_home_lock();
        let previous = std::env::var_os("MARU_TEST_HOME");
        std::env::set_var("MARU_TEST_HOME", "relative-home");

        let home_result = maru_home();
        let install_result = install_root_base();

        // Restore the previous env value on all paths (BundleTestHome Drop
        // idiom) so the mutation cannot leak into sibling tests.
        if let Some(previous) = previous.as_ref() {
            std::env::set_var("MARU_TEST_HOME", previous);
        } else {
            std::env::remove_var("MARU_TEST_HOME");
        }

        assert!(
            home_result.is_err(),
            "maru_home() must reject a relative base, got: {home_result:?}"
        );
        assert!(
            install_result.is_err(),
            "install_root_base() must reject a relative base, got: {install_result:?}"
        );
        // The guard must fire before anything is created: no tree in cwd.
        assert!(!Path::new("relative-home").exists());
    }
}
