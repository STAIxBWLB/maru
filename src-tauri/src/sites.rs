// Global site registry (~/.maru/sites.json) + work-sites directory scanner.
//
// Registry envelope (same convention as skills.json):
//   { "version": 2, "sites": [ ...entries owned by the frontend... ] }
//
// v2 (maru#667) adds per-entry `connection` (static-url | resident-loopback |
// managed-launcher), `openPolicy`, `sourceKind`, `providerKey`, `pinned`.
// v1 files migrate in memory on read and are written as v2 on the next save;
// `save_sites` refuses shell launches, non-loopback resident origins and
// unknown launcher presets before anything is written.
//
// `read_sites` is ensure-on-read: a missing or empty file is seeded with the
// default envelope. Paths resolve through skill_host::fs::maru_home which
// honors the MARU_TEST_HOME override under cfg(test), and all logic lives
// in `_internal` functions taking explicit paths so tests never touch the
// real ~/.maru.
//
// The scanner walks the immediate children of a directory (typically
// ~/workspace/work/sites) and proposes SiteCandidate records. It is
// best-effort per child directory: a malformed project never fails the
// scan, it just yields a sparser candidate.

use crate::atomic_file::{with_path_transactions, PathTransactionRequest};
use crate::site_launcher::{LauncherPreset, ACON_RESIDENT_ORIGIN};
use crate::skill_host::fs as host_fs;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SITES_SCHEMA_VERSION: u32 = 2;

/// v2 closed vocabularies (maru#667 §Registry schema v2).
const SOURCE_KINDS: &[&str] = &[
    "family-tool",
    "companion-web",
    "workspace-site",
    "external-web",
];
const OPEN_POLICIES: &[&str] = &["embedded", "system-browser", "safari-passkey"];
const ACON_PROVIDER_KEY: &str = "family:acon";

/// Cap for reading text probe files (configs, READMEs). Anything larger is
/// truncated — all real probe targets are a few KiB.
const TEXT_CAP: usize = 256 * 1024;

// ---------------------------------------------------------------------------
// Registry: ~/.maru/sites.json
// ---------------------------------------------------------------------------

fn sites_json_path() -> Result<PathBuf, String> {
    Ok(host_fs::maru_home()?.join("sites.json"))
}

fn default_sites_value() -> JsonValue {
    json!({ "version": SITES_SCHEMA_VERSION, "sites": [] })
}

/// Atomic (tmp + rename) pretty write with the trailing newline the envelope
/// files in this app carry.
fn write_sites_file(path: &Path, value: &JsonValue) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Cannot create {}: {err}", parent.display()))?;
    }
    let mut data = serde_json::to_string_pretty(value)
        .map_err(|err| format!("Cannot serialize sites.json: {err}"))?;
    data.push('\n');
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, data).map_err(|err| format!("Cannot write {}: {err}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|err| format!("Cannot replace {}: {err}", path.display()))
}

fn read_sites_internal(path: &Path) -> Result<JsonValue, String> {
    if !path.exists() {
        let value = default_sites_value();
        write_sites_file(path, &value)?;
        return Ok(value);
    }
    let buf =
        fs::read_to_string(path).map_err(|err| format!("Cannot read {}: {err}", path.display()))?;
    if buf.trim().is_empty() {
        let value = default_sites_value();
        write_sites_file(path, &value)?;
        return Ok(value);
    }
    let value: JsonValue = serde_json::from_str(&buf)
        .map_err(|err| format!("Cannot parse {}: {err}", path.display()))?;
    if !value.is_object() {
        return Err(format!(
            "{}: expected an object envelope {{ version, sites }}",
            path.display()
        ));
    }
    match value.get("version") {
        None | Some(JsonValue::Null) => Ok(migrate_envelope_on_read(value)),
        Some(version) if version == &json!(1) => Ok(migrate_envelope_on_read(value)),
        Some(version) if version == &json!(SITES_SCHEMA_VERSION) => {
            let sites = value["sites"]
                .as_array()
                .ok_or_else(|| format!("{}: restore the sites array", path.display()))?;
            for site in sites {
                let map = site.as_object().ok_or_else(|| {
                    format!(
                        "{}: every entry in the sites array must be an object",
                        path.display()
                    )
                })?;
                validate_site_v2(map).map_err(|error| {
                    format!(
                        "{}: {}: {error}; correct this entry in sites.json",
                        path.display(),
                        site_identity(map)
                    )
                })?;
            }
            Ok(value)
        }
        Some(version) => Err(format!(
            "{}: unsupported sites.json version {version}",
            path.display()
        )),
    }
}

// ---------------------------------------------------------------------------
// v2 schema: migration and validation
// ---------------------------------------------------------------------------

type SiteMap = serde_json::Map<String, JsonValue>;

fn site_identity(site: &SiteMap) -> String {
    format!(
        "site id={} label={}",
        site.get("id")
            .and_then(JsonValue::as_str)
            .unwrap_or("<missing>"),
        site.get("label")
            .and_then(JsonValue::as_str)
            .unwrap_or("<missing>")
    )
}

/// In-memory v1 -> v2 read migration. Every field the entry already has is
/// kept. An entry that cannot be migrated (an invalid `launch`) stays as it
/// is so the editor can show it and `save_sites` refuses it before writing.
fn migrate_envelope_on_read(mut value: JsonValue) -> JsonValue {
    let Some(obj) = value.as_object_mut() else {
        return value;
    };
    if let Some(JsonValue::Array(sites)) = obj.get_mut("sites") {
        let mut acon_key_free = !acon_key_taken(sites);
        for site in sites.iter_mut() {
            if let Some(map) = site.as_object_mut() {
                let _ = migrate_site_entry(map, acon_key_free);
                acon_key_free &= !has_acon_key(map);
            }
        }
        obj.insert("version".into(), json!(SITES_SCHEMA_VERSION));
    }
    value
}

/// Only one entry may hold `family:acon`. When a v1 file has several acon
/// launch entries, the first migrated one takes the key and the rest keep
/// their (identical) resident connection without a providerKey.
fn has_acon_key(site: &SiteMap) -> bool {
    site.get("providerKey").and_then(JsonValue::as_str) == Some(ACON_PROVIDER_KEY)
}

fn acon_key_taken(sites: &[JsonValue]) -> bool {
    sites
        .iter()
        .filter_map(JsonValue::as_object)
        .any(has_acon_key)
}

/// Fill the v2 fields of one entry from its v1 shape. Idempotent: an entry
/// that already has a `connection` keeps it. A valid legacy `launch` is
/// replaced by the resident acon connection; any other `launch` is refused.
fn migrate_site_entry(site: &mut SiteMap, acon_key_free: bool) -> Result<(), String> {
    let launch = site.get("launch").filter(|value| !value.is_null()).cloned();
    if let Some(launch) = launch {
        let launch = launch.as_str().ok_or(
            "site_launch_not_allowed: launch must be the Agent Console command or null; use the Sites editor to correct it",
        )?;
        crate::site_launcher::validate_launch(launch)?;
        site.remove("launch");
        let resident = site
            .get("connection")
            .and_then(|c| c.get("kind"))
            .and_then(JsonValue::as_str)
            == Some("resident-loopback");
        if !resident {
            site.insert(
                "connection".into(),
                json!({
                    "kind": "resident-loopback",
                    "origin": ACON_RESIDENT_ORIGIN,
                    "route": "/#/local/inbox",
                    "healthPath": "/healthz",
                    "fallbackPreset": "acon-local",
                }),
            );
        }
        site.entry("sourceKind")
            .or_insert_with(|| json!("family-tool"));
        if acon_key_free {
            site.entry("providerKey")
                .or_insert_with(|| json!(ACON_PROVIDER_KEY));
        }
    } else {
        site.remove("launch");
        if !site.contains_key("connection") {
            if let Some(url) = site.get("url").and_then(JsonValue::as_str) {
                let mut connection = json!({ "kind": "static-url", "url": url });
                if let Some(dev) = site.get("devUrl").filter(|value| !value.is_null()) {
                    connection["devUrl"] = dev.clone();
                }
                site.insert("connection".into(), connection);
            }
        }
        site.entry("sourceKind")
            .or_insert_with(|| json!("external-web"));
    }
    site.entry("openPolicy")
        .or_insert_with(|| json!("embedded"));
    Ok(())
}

fn is_http_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !value.contains(char::is_whitespace)
}

/// Literal loopback only: `http://127.0.0.1:<port>` or `http://[::1]:<port>`,
/// explicit non-zero port, no path, query, userinfo or trailing slash.
pub(crate) fn validate_loopback_origin(origin: &str) -> Result<(), String> {
    let refuse = || {
        format!("site_origin_not_loopback: resident-loopback origin must be http://127.0.0.1:<port> or http://[::1]:<port>, got {origin:?}")
    };
    let rest = origin.strip_prefix("http://").ok_or_else(refuse)?;
    let port = rest
        .strip_prefix("127.0.0.1:")
        .or_else(|| rest.strip_prefix("[::1]:"))
        .ok_or_else(refuse)?;
    if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(refuse());
    }
    match port.parse::<u32>() {
        Ok(n) if (1..=65535).contains(&n) => Ok(()),
        _ => Err(refuse()),
    }
}

fn optional_str<'a>(map: &'a SiteMap, key: &str) -> Result<Option<&'a str>, String> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(format!(
            "site_field_invalid: {key} must be a string or null"
        )),
    }
}

pub(crate) fn validate_local_route(route: &str) -> Result<(), String> {
    if !route.starts_with('/')
        || route.starts_with("//")
        || route.contains('\\')
        || route
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err("site_field_invalid: set route to a local absolute path in sites.json".into());
    }
    Ok(())
}

fn validate_route(map: &SiteMap) -> Result<(), String> {
    optional_str(map, "route")?.map_or(Ok(()), validate_local_route)
}

fn validate_preset(value: &str) -> Result<(), String> {
    use serde::de::value::{Error, StrDeserializer};
    LauncherPreset::deserialize(StrDeserializer::<Error>::new(value))
        .map(|_| ())
        .map_err(|_| format!("site_preset_unknown: {value:?} is not a launcher preset (acon-local, ahub-all, ahub-workspace, vmem-ui)"))
}

fn validate_connection(connection: &JsonValue) -> Result<(), String> {
    let map = connection
        .as_object()
        .ok_or("site_connection_invalid: connection must be an object")?;
    match map.get("kind").and_then(JsonValue::as_str) {
        Some("static-url") => {
            let url = optional_str(map, "url")?
                .ok_or("site_connection_invalid: static-url needs a url")?;
            if !is_http_url(url) {
                return Err(format!(
                    "site_connection_invalid: url must be http(s), got {url:?}"
                ));
            }
            if let Some(dev) = optional_str(map, "devUrl")? {
                if !is_http_url(dev) {
                    return Err(format!(
                        "site_connection_invalid: devUrl must be http(s), got {dev:?}"
                    ));
                }
            }
            match map.get("preferDev") {
                None | Some(JsonValue::Bool(_)) => Ok(()),
                Some(_) => Err("site_connection_invalid: preferDev must be a boolean".into()),
            }
        }
        Some("resident-loopback") => {
            let origin = optional_str(map, "origin")?
                .ok_or("site_connection_invalid: resident-loopback needs an origin")?;
            validate_loopback_origin(origin)?;
            validate_route(map)?;
            if map.get("healthPath").and_then(JsonValue::as_str) != Some("/healthz") {
                return Err("site_connection_invalid: healthPath must be \"/healthz\"".into());
            }
            if let Some(preset) = optional_str(map, "fallbackPreset")? {
                validate_preset(preset)?;
            }
            Ok(())
        }
        Some("managed-launcher") => {
            let preset = optional_str(map, "preset")?
                .ok_or("site_connection_invalid: managed-launcher needs a preset")?;
            validate_preset(preset)?;
            validate_route(map)
        }
        other => Err(format!(
            "site_connection_invalid: unknown connection kind {:?}",
            other.unwrap_or("<missing>")
        )),
    }
}

fn validate_enum(map: &SiteMap, key: &str, allowed: &[&str]) -> Result<(), String> {
    match optional_str(map, key)? {
        Some(value) if !allowed.contains(&value) => Err(format!(
            "site_field_invalid: {key} {value:?} is not one of {}",
            allowed.join(", ")
        )),
        _ => Ok(()),
    }
}

fn validate_site_v2(site: &SiteMap) -> Result<(), String> {
    if site.contains_key("launch") {
        return Err(
            "site_launch_not_allowed: v2 entries carry a connection, not a launch command".into(),
        );
    }
    let connection = site
        .get("connection")
        .ok_or("site_connection_invalid: entry needs a connection or an http(s) url")?;
    validate_connection(connection)?;
    validate_enum(site, "sourceKind", SOURCE_KINDS)?;
    validate_enum(site, "openPolicy", OPEN_POLICIES)?;
    if let Some(key) = optional_str(site, "providerKey")? {
        if key.trim().is_empty() {
            return Err("site_field_invalid: providerKey must not be empty".into());
        }
    }
    match site.get("pinned") {
        None | Some(JsonValue::Null) | Some(JsonValue::Bool(_)) => Ok(()),
        Some(_) => Err("site_field_invalid: pinned must be a boolean".into()),
    }
}

/// Migrate and validate every entry, refusing the whole save on the first
/// bad entry or a repeated providerKey.
fn normalize_sites_for_save(sites: &mut [JsonValue]) -> Result<(), String> {
    let mut provider_keys = std::collections::HashSet::new();
    let mut acon_key_free = !acon_key_taken(sites);
    for site in sites.iter_mut() {
        let map = site
            .as_object_mut()
            .ok_or("site_entry_invalid: every site must be a JSON object")?;
        let identity = site_identity(map);
        if let Some(connection) = map.get("connection") {
            validate_connection(connection)
                .map_err(|error| format!("{identity}: {error}; correct the entry in sites.json"))?;
        }
        migrate_site_entry(map, acon_key_free)
            .and_then(|()| validate_site_v2(map))
            .map_err(|error| format!("{identity}: {error}; correct the entry in sites.json"))?;
        acon_key_free &= !has_acon_key(map);
        if let Some(key) = map.get("providerKey").and_then(JsonValue::as_str) {
            if !provider_keys.insert(key.to_string()) {
                return Err(format!(
                    "{identity}: site_provider_key_duplicate: {key:?} appears more than once"
                ));
            }
        }
    }
    Ok(())
}

fn save_sites_internal(path: &Path, mut value: JsonValue) -> Result<(), String> {
    let obj = value
        .as_object_mut()
        .ok_or_else(|| "sites.json payload must be a JSON object".to_string())?;
    match obj.get("sites") {
        Some(JsonValue::Array(_)) => {}
        _ => return Err("sites.json payload must contain a \"sites\" array".to_string()),
    }
    match obj.get("version") {
        None | Some(JsonValue::Null) => {}
        Some(version) if version == &json!(1) || version == &json!(SITES_SCHEMA_VERSION) => {}
        Some(version) => {
            return Err(format!(
                "sites.json version {version} is not supported (expected 1 or 2)"
            ))
        }
    }
    obj.insert("version".into(), json!(SITES_SCHEMA_VERSION));
    if let Some(JsonValue::Array(sites)) = obj.get_mut("sites") {
        normalize_sites_for_save(sites)?;
    }
    write_sites_file(path, &value)
}

pub fn read_sites() -> Result<JsonValue, String> {
    let path = sites_json_path()?;
    with_path_transactions(sites_registry_admission()?, |lease| {
        lease.before_effect()?;
        read_sites_internal(&path)
    })
}

pub fn save_sites(value: JsonValue) -> Result<(), String> {
    let path = sites_json_path()?;
    with_path_transactions(sites_registry_admission()?, |lease| {
        lease.before_effect()?;
        save_sites_internal(&path, value)
    })
}

fn sites_registry_admission() -> Result<PathTransactionRequest, String> {
    PathTransactionRequest::new(vec![sites_json_path()?])
}

/// Owned IPC boundaries; the synchronous entry points remain available to
/// Rust callers.
pub mod ipc {
    use super::*;

    #[cfg(test)]
    use crate::atomic_file::PathTransactionLease;

    #[tauri::command]
    pub async fn read_sites() -> Result<JsonValue, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            if let Ok(key) = super::sites_json_path() {
                PathTransactionLease::test_stage(&[key], "worker:read_sites");
            }
            super::read_sites()
        })
        .await
        .map_err(|err| format!("read_sites_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn save_sites(value: JsonValue) -> Result<(), String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            if let Ok(key) = super::sites_json_path() {
                PathTransactionLease::test_stage(&[key], "worker:save_sites");
            }
            super::save_sites(value)
        })
        .await
        .map_err(|err| format!("save_sites_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn scan_work_sites(dir: String) -> Result<Vec<SiteCandidate>, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            {
                let key = host_fs::expand_tilde(&dir);
                PathTransactionLease::test_stage(&[key], "worker:scan_work_sites");
            }
            super::scan_work_sites(dir)
        })
        .await
        .map_err(|err| format!("scan_work_sites_task_failed: {err}"))?
    }
}

// ---------------------------------------------------------------------------
// Scanner
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteCandidate {
    pub dir_name: String,
    pub label: String,
    pub local_path: String,
    pub url: Option<String>,
    pub dev_url: Option<String>,
    /// Which probe produced `url`:
    /// "astroConfig" | "cname" | "packageHomepage" | "readme" | "none"
    pub source: String,
}

/// Project roots probed inside each candidate dir, in priority order.
const PROBE_ROOTS: &[&str] = &[".", "astro", "site"];
/// CNAME locations probed inside each existing probe root.
const CNAME_RELATIVE: &[&str] = &["CNAME", "public/CNAME", "docs/CNAME"];
const ASTRO_CONFIG_NAMES: &[&str] = &["astro.config.mjs", "astro.config.js", "astro.config.ts"];
/// package.json names that describe the probe root, not the site.
const GENERIC_PACKAGE_NAMES: &[&str] = &["astro", "site"];
/// Domains never accepted from README lines (badges, framework links).
const URL_DOMAIN_DENYLIST: &[&str] = &["shields.io", "astro.build"];

fn astro_site_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // matches:  site: 'https://halla.ai',  |  site: "https://x"  |  site: `https://x`
    // \b instead of a line maru so one-line configs
    // (`export default { site: '...' }`) match too.
    RE.get_or_init(|| Regex::new(r#"\bsite\s*:\s*["'`](https?://[^"'`\s]+)["'`]"#).unwrap())
}

fn readme_keyword_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // English keywords word-bounded so e.g. "delivery" never matches.
    RE.get_or_init(|| Regex::new(r"(?i)\b(live|production|homepage)\b|운영|배포").unwrap())
}

fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // Stops at whitespace, quotes, backticks, markdown/link delimiters.
    RE.get_or_init(|| Regex::new(r#"https?://[^\s<>"'`)\]]+"#).unwrap())
}

fn port_flag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // --port 8080 | --port=8080 | -p 8080
    RE.get_or_init(|| Regex::new(r"(?:--port|-p)[ =]+(\d{2,5})").unwrap())
}

pub fn scan_work_sites(dir: String) -> Result<Vec<SiteCandidate>, String> {
    let root = host_fs::expand_tilde(&dir);
    if !root.is_dir() {
        return Err(format!("Not a directory: {}", root.display()));
    }
    let entries =
        fs::read_dir(&root).map_err(|err| format!("Cannot read {}: {err}", root.display()))?;
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        // is_dir() follows symlinks; broken symlinks and files fall out here.
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    Ok(dirs.iter().filter_map(|dir| scan_site_dir(dir)).collect())
}

/// Best-effort probe of a single candidate directory. Returns None only for
/// dirs that cannot be candidates at all (hidden, non-UTF8 name).
fn scan_site_dir(dir: &Path) -> Option<SiteCandidate> {
    let dir_name = dir.file_name()?.to_str()?.to_string();
    if dir_name.starts_with('.') {
        return None;
    }

    let roots: Vec<PathBuf> = PROBE_ROOTS
        .iter()
        .map(|root| {
            if *root == "." {
                dir.to_path_buf()
            } else {
                dir.join(root)
            }
        })
        .filter(|path| path.is_dir())
        .collect();

    // Primary package.json = first probe root that has one.
    let package_value: Option<JsonValue> = roots
        .iter()
        .map(|root| root.join("package.json"))
        .find(|path| path.is_file())
        .and_then(|path| read_text_capped(&path, TEXT_CAP))
        .and_then(|text| serde_json::from_str(&text).ok());

    let (url, source) = discover_url(dir, &roots, package_value.as_ref());
    let dev_url = package_value.as_ref().and_then(dev_url_from_package);
    let label = discover_label(&dir_name, dir, package_value.as_ref());

    Some(SiteCandidate {
        dir_name,
        label,
        local_path: dir.to_string_lossy().to_string(),
        url,
        dev_url,
        source,
    })
}

/// URL source priority: astro config `site:` > CNAME > package.json
/// "homepage" > README live/운영/배포/homepage/production line.
fn discover_url(
    dir: &Path,
    roots: &[PathBuf],
    package: Option<&JsonValue>,
) -> (Option<String>, String) {
    for root in roots {
        for name in ASTRO_CONFIG_NAMES {
            if let Some(text) = read_text_capped(&root.join(name), TEXT_CAP) {
                if let Some(cap) = astro_site_re().captures(&text) {
                    return (
                        Some(cap[1].trim_end_matches('/').to_string()),
                        "astroConfig".to_string(),
                    );
                }
            }
        }
    }
    for root in roots {
        for rel in CNAME_RELATIVE {
            if let Some(url) = cname_url(&root.join(rel)) {
                return (Some(url), "cname".to_string());
            }
        }
    }
    if let Some(homepage) = package
        .and_then(|p| p.get("homepage"))
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
    {
        return (
            Some(homepage.trim_end_matches('/').to_string()),
            "packageHomepage".to_string(),
        );
    }
    if let Some(url) = readme_url(&dir.join("README.md")) {
        return (Some(url), "readme".to_string());
    }
    (None, "none".to_string())
}

fn cname_url(path: &Path) -> Option<String> {
    let text = read_text_capped(path, 4096)?;
    let domain = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))?;
    if domain.contains(' ') || domain.contains("://") || !domain.contains('.') {
        return None;
    }
    Some(format!("https://{domain}"))
}

fn readme_url(path: &Path) -> Option<String> {
    let text = read_text_capped(path, TEXT_CAP)?;
    for line in text.lines() {
        if !readme_keyword_re().is_match(line) {
            continue;
        }
        for found in url_re().find_iter(line) {
            let url = found
                .as_str()
                .trim_end_matches(['.', ',', ';', ':', '*', '`']);
            if URL_DOMAIN_DENYLIST.iter().any(|deny| url.contains(deny)) {
                continue;
            }
            return Some(url.to_string());
        }
    }
    None
}

fn dev_url_from_package(package: &JsonValue) -> Option<String> {
    let dev = package.get("scripts")?.get("dev")?.as_str()?;
    if let Some(cap) = port_flag_re().captures(dev) {
        return Some(format!("http://localhost:{}", &cap[1]));
    }
    let port = if dev.contains("astro") {
        4321
    } else if dev.contains("next") {
        3000
    } else if dev.contains("vite") {
        5173
    } else {
        return None;
    };
    Some(format!("http://localhost:{port}"))
}

/// Label priority: package.json name (skipping generic probe-root names like
/// "astro"/"site") > first README H1 > directory name.
fn discover_label(dir_name: &str, dir: &Path, package: Option<&JsonValue>) -> String {
    if let Some(name) = package
        .and_then(|p| p.get("name"))
        .and_then(JsonValue::as_str)
        .map(str::trim)
    {
        if !name.is_empty() && !GENERIC_PACKAGE_NAMES.contains(&name) {
            return name.to_string();
        }
    }
    if let Some(h1) = readme_h1(&dir.join("README.md")) {
        return h1;
    }
    dir_name.to_string()
}

fn readme_h1(path: &Path) -> Option<String> {
    let text = read_text_capped(path, TEXT_CAP)?;
    for line in text.lines().take(20) {
        if let Some(rest) = line.strip_prefix("# ") {
            let title = rest.trim();
            if !title.is_empty() {
                return Some(title.to_string());
            }
        }
    }
    None
}

/// Lossy, size-capped text read. None on any IO error (missing file, broken
/// symlink, permission) — probes are best-effort.
fn read_text_capped(path: &Path, cap: usize) -> Option<String> {
    let data = fs::read(path).ok()?;
    let slice = if data.len() > cap {
        &data[..cap]
    } else {
        &data[..]
    };
    Some(String::from_utf8_lossy(slice).into_owned())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    #[test]
    fn registry_refuses_shell_launchers_without_changing_existing_sites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sites.json");
        let before = br#"{"version":1,"sites":[{"url":"https://example.com"}]}"#;
        std::fs::write(&path, before).unwrap();
        let error = super::save_sites_internal(
            &path,
            serde_json::json!({"sites":[{"id":"broken-console","label":"Broken Console","url":"https://example.com","launch":"sh -c 'acon ui'"}]}),
        )
        .unwrap_err();
        assert!(error.contains("site_launch_not_allowed"));
        assert!(error.contains("broken-console") && error.contains("Broken Console"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        super::save_sites_internal(&path, serde_json::json!({"sites":[{"url":"https://example.com"},{"launch":"acon ui --no-open --json"}]})).unwrap();
    }

    use super::*;
    use tempfile::TempDir;

    #[test]
    fn local_route_accepts_console_palette_before_fragment() {
        for route in [
            "/?palette=maru#/local/inbox",
            "/?ticket=a%20b&palette=maru#/custom",
            "/?palette=system#/custom",
        ] {
            validate_local_route(route).unwrap();
        }
    }

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn candidate_for<'a>(out: &'a [SiteCandidate], dir: &str) -> &'a SiteCandidate {
        out.iter()
            .find(|c| c.dir_name == dir)
            .unwrap_or_else(|| panic!("no candidate for {dir}"))
    }

    // -- registry ----------------------------------------------------------

    #[test]
    fn read_sites_seeds_envelope_when_missing() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join(".maru/sites.json");
        let value = read_sites_internal(&path).unwrap();
        assert_eq!(value, json!({ "version": 2, "sites": [] }));
        let on_disk = fs::read_to_string(&path).unwrap();
        assert!(on_disk.ends_with('\n'), "envelope files end with newline");
    }

    #[test]
    fn read_sites_reseeds_empty_file() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        write(&path, "  \n");
        assert_eq!(
            read_sites_internal(&path).unwrap(),
            json!({ "version": 2, "sites": [] })
        );
    }

    #[test]
    fn sites_round_trip_preserves_payload() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        let payload = json!({
            "version": 2,
            "sites": [ {
                "id": "halla", "label": "Halla AI", "url": "https://halla.ai",
                "connection": { "kind": "static-url", "url": "https://halla.ai", "devUrl": "http://localhost:4321", "preferDev": false },
                "openPolicy": "system-browser", "sourceKind": "workspace-site",
                "providerKey": "workspace:halla", "pinned": true
            }, {
                "id": "vmem", "label": "vmem", "url": "http://127.0.0.1",
                "connection": { "kind": "managed-launcher", "preset": "vmem-ui", "route": null },
                "openPolicy": "embedded", "sourceKind": "family-tool", "providerKey": "family:vmem-ui"
            } ]
        });
        save_sites_internal(&path, payload.clone()).unwrap();
        assert_eq!(read_sites_internal(&path).unwrap(), payload);
        // A second save of the read value is byte-stable.
        let first = fs::read(&path).unwrap();
        save_sites_internal(&path, read_sites_internal(&path).unwrap()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), first);
    }

    fn acon_resident() -> JsonValue {
        json!({
            "kind": "resident-loopback", "origin": "http://127.0.0.1:8790",
            "route": "/#/local/inbox", "healthPath": "/healthz", "fallbackPreset": "acon-local"
        })
    }

    #[test]
    fn v1_read_migrates_acon_launch_and_url_entries_losslessly() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        let v1 = r#"{"version":1,"sites":[
            {"id":"a","label":"Console","url":"http://127.0.0.1","launch":"acon ui --no-open --json","category":"Tools","order":3,"notes":"n"},
            {"id":"b","label":"Legacy","url":"http://127.0.0.1","launch":"acon ui --json"},
            {"id":"c","label":"Site","url":"https://x.example","devUrl":"http://localhost:4321","localPath":"/w/x","launch":null},
            {"id":"d","label":"Plain","url":"https://y.example","devUrl":null}
        ]}"#;
        write(&path, v1);
        let value = read_sites_internal(&path).unwrap();
        assert_eq!(value["version"], json!(2));
        let sites = value["sites"].as_array().unwrap();
        for acon in &sites[0..2] {
            assert_eq!(acon["connection"], acon_resident());
            assert_eq!(acon["sourceKind"], json!("family-tool"));
            assert_eq!(acon["openPolicy"], json!("embedded"));
            assert!(acon.get("launch").is_none());
        }
        // Only one entry holds the provider key so a later save is not refused.
        assert_eq!(sites[0]["providerKey"], json!("family:acon"));
        assert!(sites[1].get("providerKey").is_none());
        assert_eq!(sites[0]["category"], json!("Tools"));
        assert_eq!(sites[0]["order"], json!(3));
        assert_eq!(sites[0]["notes"], json!("n"));
        assert_eq!(
            sites[2]["connection"],
            json!({ "kind": "static-url", "url": "https://x.example", "devUrl": "http://localhost:4321" })
        );
        assert_eq!(sites[2]["localPath"], json!("/w/x"));
        assert_eq!(sites[2]["devUrl"], json!("http://localhost:4321"));
        assert!(sites[2].get("launch").is_none());
        assert_eq!(
            sites[3]["connection"],
            json!({ "kind": "static-url", "url": "https://y.example" })
        );
        assert_eq!(sites[3]["sourceKind"], json!("external-web"));
        assert!(sites[2].get("providerKey").is_none());
        // Reading never rewrites an existing file.
        assert_eq!(fs::read_to_string(&path).unwrap(), v1);
        // The migrated value saves and reads back unchanged.
        save_sites_internal(&path, value.clone()).unwrap();
        assert_eq!(read_sites_internal(&path).unwrap(), value);
    }

    #[test]
    fn v1_save_migrates_before_writing() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        save_sites_internal(
            &path,
            json!({ "version": 1, "sites": [ { "id": "a", "url": "http://127.0.0.1", "launch": "acon ui --no-open --json" } ] }),
        )
        .unwrap();
        let on_disk: JsonValue = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk["version"], json!(2));
        assert_eq!(on_disk["sites"][0]["connection"], acon_resident());
        assert!(on_disk["sites"][0].get("launch").is_none());
    }

    fn assert_refused(sites: JsonValue, code: &str) {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        let before = b"{\"version\":2,\"sites\":[]}\n";
        fs::write(&path, before).unwrap();
        let error =
            save_sites_internal(&path, json!({ "version": 2, "sites": sites })).unwrap_err();
        assert!(error.contains(code), "{code} not in {error}");
        assert_eq!(fs::read(&path).unwrap(), before, "refusal must not write");
    }

    #[test]
    fn save_refuses_shell_launch_non_loopback_origin_and_unknown_preset() {
        for launch in [
            "sh -c 'acon ui'",
            "acon ui --no-open --json; rm -rf ~",
            "/usr/bin/acon ui",
            "",
        ] {
            assert_refused(
                json!([{ "id": "x", "url": "https://e.example", "launch": launch }]),
                "site_launch_not_allowed",
            );
        }
        assert_refused(
            json!([{ "id": "x", "url": "https://e.example", "launch": 7 }]),
            "site_launch_not_allowed",
        );
        for origin in [
            "http://localhost:8790",
            "https://127.0.0.1:8790",
            "http://127.0.0.1",
            "http://127.0.0.1:",
            "http://127.0.0.1:0",
            "http://127.0.0.1:70000",
            "http://127.0.0.1:8790/",
            "http://127.0.0.2:8790",
            "http://10.0.0.1:8790",
            "http://evil.example:8790",
            "http://127.0.0.1:8790@evil.example",
            "http://[::1]",
            "http://user@127.0.0.1:8790",
        ] {
            let mut connection = acon_resident();
            connection["origin"] = json!(origin);
            assert_refused(
                json!([{ "id": "x", "connection": connection }]),
                "site_origin_not_loopback",
            );
        }
        let mut ipv6 = acon_resident();
        ipv6["origin"] = json!("http://[::1]:9000");
        let tmp = TempDir::new().unwrap();
        save_sites_internal(
            &tmp.path().join("ok.json"),
            json!({ "sites": [{ "id": "v6", "connection": ipv6 }] }),
        )
        .unwrap();

        let mut bad_fallback = acon_resident();
        bad_fallback["fallbackPreset"] = json!("bash");
        assert_refused(
            json!([{ "id": "x", "connection": bad_fallback }]),
            "site_preset_unknown",
        );
        assert_refused(
            json!([{ "id": "x", "connection": { "kind": "managed-launcher", "preset": "acon ui" } }]),
            "site_preset_unknown",
        );
        assert_refused(
            json!([{ "id": "x", "connection": { "kind": "exec", "argv": ["sh"] } }]),
            "site_connection_invalid",
        );
        assert_refused(
            json!([{ "id": "x", "connection": { "kind": "static-url", "url": "file:///etc/passwd" } }]),
            "site_connection_invalid",
        );
        assert_refused(
            json!([{ "id": "x", "url": "https://e.example", "openPolicy": "terminal" }]),
            "site_field_invalid",
        );
        assert_refused(
            json!([{ "id": "x", "url": "https://e.example", "sourceKind": "x" }]),
            "site_field_invalid",
        );
        assert_refused(
            json!([{ "id": "x", "url": "https://e.example", "pinned": "yes" }]),
            "site_field_invalid",
        );
        assert_refused(
            json!([{ "id": "a", "url": "https://e.example", "providerKey": "k" }, { "id": "b", "url": "https://f.example", "providerKey": "k" }]),
            "site_provider_key_duplicate",
        );
        let mut wrong_health = acon_resident();
        wrong_health["healthPath"] = json!("/");
        assert_refused(
            json!([{ "id": "x", "connection": wrong_health }]),
            "site_connection_invalid",
        );
    }

    #[test]
    fn save_refuses_unknown_envelope_version() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        let error = save_sites_internal(&path, json!({ "version": 3, "sites": [] })).unwrap_err();
        assert!(error.contains("not supported"));
        assert!(!path.exists());
    }

    #[test]
    fn v1_read_keeps_invalid_launch_for_the_editor() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        write(
            &path,
            r#"{"version":1,"sites":[{"id":"x","url":"http://127.0.0.1","launch":"sh -c x"}]}"#,
        );
        let value = read_sites_internal(&path).unwrap();
        assert_eq!(value["sites"][0]["launch"], json!("sh -c x"));
        assert!(save_sites_internal(&path, value)
            .unwrap_err()
            .contains("site_launch_not_allowed"));
    }

    #[test]
    fn sites_round_trip_preserves_v1_shaped_payload_fields() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        let payload = json!({
            "version": 1,
            "sites": [ { "label": "Halla AI", "url": "https://halla.ai" } ]
        });
        save_sites_internal(&path, payload).unwrap();
        assert_eq!(
            read_sites_internal(&path).unwrap(),
            json!({ "version": 2, "sites": [ {
                "label": "Halla AI", "url": "https://halla.ai",
                "connection": { "kind": "static-url", "url": "https://halla.ai" },
                "sourceKind": "external-web", "openPolicy": "embedded"
            } ] })
        );
    }

    #[test]
    fn save_sites_injects_version_and_rejects_malformed() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        save_sites_internal(&path, json!({ "sites": [] })).unwrap();
        assert_eq!(
            read_sites_internal(&path).unwrap()["version"],
            json!(SITES_SCHEMA_VERSION)
        );
        assert!(save_sites_internal(&path, json!([1, 2])).is_err());
        assert!(save_sites_internal(&path, json!({ "version": 1 })).is_err());
        assert!(save_sites_internal(&path, json!({ "sites": "nope" })).is_err());
    }

    #[test]
    fn read_sites_rejects_non_object_envelope() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("sites.json");
        write(&path, "[1, 2, 3]\n");
        assert!(read_sites_internal(&path).is_err());
    }

    // -- scanner: URL source priority ---------------------------------------

    #[test]
    fn scanner_prefers_astro_config_over_everything() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("alpha");
        write(
            &dir.join("astro.config.mjs"),
            "export default { site: 'https://alpha.example/', };\n",
        );
        write(&dir.join("public/CNAME"), "cname.example\n");
        write(
            &dir.join("package.json"),
            r#"{ "name": "alpha", "homepage": "https://homepage.example", "scripts": { "dev": "astro dev" } }"#,
        );
        write(
            &dir.join("README.md"),
            "# Alpha\n\nLive: https://readme.example\n",
        );
        let out = scan_work_sites(tmp.path().to_string_lossy().to_string()).unwrap();
        let c = candidate_for(&out, "alpha");
        assert_eq!(c.url.as_deref(), Some("https://alpha.example"));
        assert_eq!(c.source, "astroConfig");
        assert_eq!(c.dev_url.as_deref(), Some("http://localhost:4321"));
        assert_eq!(c.label, "alpha");
    }

    #[test]
    fn scanner_falls_back_to_cname() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("bravo");
        write(&dir.join("docs/CNAME"), "courses.jeju.ai\n");
        write(&dir.join("package.json"), r#"{ "name": "bravo" }"#);
        let out = scan_work_sites(tmp.path().to_string_lossy().to_string()).unwrap();
        let c = candidate_for(&out, "bravo");
        assert_eq!(c.url.as_deref(), Some("https://courses.jeju.ai"));
        assert_eq!(c.source, "cname");
    }

    #[test]
    fn scanner_falls_back_to_package_homepage() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("charlie");
        write(
            &dir.join("package.json"),
            r#"{ "name": "charlie", "homepage": "https://charlie.example/", "scripts": { "dev": "next dev" } }"#,
        );
        write(
            &dir.join("README.md"),
            "# Charlie\n\nLive: https://readme.example\n",
        );
        let out = scan_work_sites(tmp.path().to_string_lossy().to_string()).unwrap();
        let c = candidate_for(&out, "charlie");
        assert_eq!(c.url.as_deref(), Some("https://charlie.example"));
        assert_eq!(c.source, "packageHomepage");
        assert_eq!(c.dev_url.as_deref(), Some("http://localhost:3000"));
    }

    #[test]
    fn scanner_falls_back_to_readme_url() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("delta");
        // Real-world shapes: Korean keyword + backtick-wrapped URL.
        write(
            &dir.join("README.md"),
            "# Delta\n\n운영 URL: `https://kbs-jeju-election.vercel.app`\n",
        );
        let out = scan_work_sites(tmp.path().to_string_lossy().to_string()).unwrap();
        let c = candidate_for(&out, "delta");
        assert_eq!(
            c.url.as_deref(),
            Some("https://kbs-jeju-election.vercel.app")
        );
        assert_eq!(c.source, "readme");
        assert_eq!(c.label, "Delta", "label falls back to README H1");
    }

    #[test]
    fn scanner_readme_skips_badge_urls_and_markdown_link_parens() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("echo");
        write(
            &dir.join("README.md"),
            "# Echo\n\n[![Website](https://img.shields.io/badge/website-live-brightgreen)](https://echo.example)\n**Live site:** [echo](https://echo.example/path)\n",
        );
        let out = scan_work_sites(tmp.path().to_string_lossy().to_string()).unwrap();
        let c = candidate_for(&out, "echo");
        assert_eq!(c.url.as_deref(), Some("https://echo.example"));
        assert_eq!(c.source, "readme");
    }

    // -- scanner: nested probe roots -----------------------------------------

    #[test]
    fn scanner_probes_nested_astro_root_and_skips_generic_package_name() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("foxtrot");
        // Mirrors halla-ai/staixbwlb: astro/ holds the project, package name
        // is the useless "astro", top-level README has the H1.
        write(
            &dir.join("astro/astro.config.mjs"),
            "export default { site: 'https://foxtrot.example' }\n",
        );
        write(
            &dir.join("astro/package.json"),
            r#"{ "name": "astro", "scripts": { "dev": "astro dev" } }"#,
        );
        write(&dir.join("site/legacy.html"), "<html></html>");
        write(&dir.join("README.md"), "# STAI × BWLB\n");
        let out = scan_work_sites(tmp.path().to_string_lossy().to_string()).unwrap();
        let c = candidate_for(&out, "foxtrot");
        assert_eq!(c.url.as_deref(), Some("https://foxtrot.example"));
        assert_eq!(c.source, "astroConfig");
        assert_eq!(c.dev_url.as_deref(), Some("http://localhost:4321"));
        assert_eq!(c.label, "STAI × BWLB");
    }

    // -- scanner: tolerance ---------------------------------------------------

    #[test]
    fn scanner_tolerates_garbage_and_returns_null_url_candidates() {
        let tmp = TempDir::new().unwrap();
        // Empty dir.
        fs::create_dir_all(tmp.path().join("empty")).unwrap();
        // Dir with invalid package.json.
        write(&tmp.path().join("broken/package.json"), "{ not json");
        // Hidden dir must be skipped.
        fs::create_dir_all(tmp.path().join(".git")).unwrap();
        // Loose file at top level must be ignored.
        write(&tmp.path().join("stray.txt"), "hi");
        // Broken symlink inside a dir must not abort the dir's probe.
        #[cfg(unix)]
        {
            fs::create_dir_all(tmp.path().join("symlinked")).unwrap();
            std::os::unix::fs::symlink(
                tmp.path().join("does-not-exist"),
                tmp.path().join("symlinked/.env.local"),
            )
            .unwrap();
        }
        // One good dir to prove the scan still produces useful output.
        write(&tmp.path().join("good/CNAME"), "good.example\n");

        let out = scan_work_sites(tmp.path().to_string_lossy().to_string()).unwrap();

        let empty = candidate_for(&out, "empty");
        assert_eq!(empty.url, None);
        assert_eq!(empty.source, "none");
        assert_eq!(empty.label, "empty");

        let broken = candidate_for(&out, "broken");
        assert_eq!(broken.url, None);
        assert_eq!(broken.dev_url, None);

        assert!(out.iter().all(|c| c.dir_name != ".git"));
        assert_eq!(
            candidate_for(&out, "good").url.as_deref(),
            Some("https://good.example")
        );
    }

    #[test]
    fn scan_rejects_missing_directory() {
        assert!(scan_work_sites("/definitely/not/a/real/dir-xyz".to_string()).is_err());
    }

    // -- scanner: dev url ------------------------------------------------------

    #[test]
    fn dev_url_detection_per_framework_and_explicit_port() {
        let next = json!({ "scripts": { "dev": "next dev" } });
        let vite = json!({ "scripts": { "dev": "vite --host" } });
        let astro = json!({ "scripts": { "dev": "astro dev" } });
        let explicit = json!({ "scripts": { "dev": "astro dev --port 8080" } });
        let unknown = json!({ "scripts": { "dev": "make serve" } });
        let none = json!({ "name": "x" });
        assert_eq!(
            dev_url_from_package(&next).as_deref(),
            Some("http://localhost:3000")
        );
        assert_eq!(
            dev_url_from_package(&vite).as_deref(),
            Some("http://localhost:5173")
        );
        assert_eq!(
            dev_url_from_package(&astro).as_deref(),
            Some("http://localhost:4321")
        );
        assert_eq!(
            dev_url_from_package(&explicit).as_deref(),
            Some("http://localhost:8080")
        );
        assert_eq!(dev_url_from_package(&unknown), None);
        assert_eq!(dev_url_from_package(&none), None);
    }

    mod phase08_23 {
        use super::*;
        use crate::atomic_file::phase08_06::{boundary, run, Held, Home};
        use std::sync::mpsc;
        use std::time::Duration;

        fn start<F>(future: F) -> mpsc::Receiver<F::Output>
        where
            F: std::future::Future + Send + 'static,
            F::Output: Send + 'static,
        {
            let (tx, rx) = mpsc::channel();
            tauri::async_runtime::spawn(async move {
                let _ = tx.send(future.await);
            });
            rx
        }

        fn done<T>(rx: mpsc::Receiver<T>) -> T {
            rx.recv_timeout(Duration::from_secs(10))
                .expect("fixture completion")
        }

        fn payload(label: &str) -> JsonValue {
            json!({
                "version": 2,
                "sites": [ {
                    "label": label, "url": "https://example.com",
                    "connection": { "kind": "static-url", "url": "https://example.com" },
                    "sourceKind": "external-web", "openPolicy": "embedded"
                } ]
            })
        }

        #[test]
        fn phase08_23_sites_wrappers_yield_same_poll_and_map_join_failure() {
            let home = Home::new();
            let registry = sites_json_path().unwrap();
            boundary(registry.clone(), "read_sites", ipc::read_sites());
            boundary(registry, "save_sites", ipc::save_sites(payload("boundary")));
            let scan_dir = home.root.path().join("scan-root");
            fs::create_dir_all(&scan_dir).unwrap();
            boundary(
                scan_dir.clone(),
                "scan_work_sites",
                ipc::scan_work_sites(scan_dir.to_string_lossy().to_string()),
            );
        }

        #[test]
        fn phase08_23_sites_real_fixture_results_and_rejections() {
            let _home = Home::new();
            let seeded = run(ipc::read_sites()).unwrap();
            assert_eq!(seeded, json!({ "version": 2, "sites": [] }));
            let registry = sites_json_path().unwrap();
            assert!(registry.exists());

            run(ipc::save_sites(payload("Fixture"))).unwrap();
            let reloaded = run(ipc::read_sites()).unwrap();
            assert_eq!(reloaded, payload("Fixture"));

            let err = run(ipc::save_sites(json!({ "sites": "nope" }))).unwrap_err();
            assert!(err.contains("\"sites\" array"));

            let scan_root = tempfile::tempdir().unwrap();
            write(&scan_root.path().join("alpha/CNAME"), "alpha.example\n");
            let scanned = run(ipc::scan_work_sites(
                scan_root.path().to_string_lossy().to_string(),
            ))
            .unwrap();
            let alpha = candidate_for(&scanned, "alpha");
            assert_eq!(alpha.url.as_deref(), Some("https://alpha.example"));

            let err = run(ipc::scan_work_sites(
                "/definitely/not/a/real/dir-xyz".to_string(),
            ))
            .unwrap_err();
            assert!(err.contains("Not a directory"));
        }

        #[test]
        fn phase08_23_sites_serializes_registry_both_orders() {
            for read_first in [false, true] {
                let home = Home::new();
                let registry = sites_json_path().unwrap();
                let admitted = Held::new(registry.clone(), "admitted");
                if read_first {
                    let first = start(ipc::read_sites());
                    admitted.wait();
                    let waiting = Held::new(registry.clone(), "before-admission");
                    let second = start(ipc::save_sites(payload("Writer")));
                    waiting.wait();
                    waiting.release();
                    assert!(
                        second.recv_timeout(Duration::from_millis(30)).is_err(),
                        "sites writer must wait while the seeding reader holds admission"
                    );
                    admitted.release();
                    done(first).unwrap();
                    done(second).unwrap();
                } else {
                    let first = start(ipc::save_sites(payload("Writer")));
                    admitted.wait();
                    let waiting = Held::new(registry.clone(), "before-admission");
                    let second = start(ipc::read_sites());
                    waiting.wait();
                    waiting.release();
                    assert!(
                        second.recv_timeout(Duration::from_millis(30)).is_err(),
                        "seeding reader must wait while the sites writer holds admission"
                    );
                    admitted.release();
                    done(first).unwrap();
                    done(second).unwrap();
                }
                let final_value = read_sites_internal(&registry).unwrap();
                assert_eq!(
                    final_value,
                    payload("Writer"),
                    "serialized writer payload must survive the reader in either order"
                );
            }
        }

        #[test]
        fn phase08_23_sites_error_releases_admission_and_retry_recovers() {
            let _home = Home::new();
            let registry = sites_json_path().unwrap();
            let err = run(ipc::save_sites(json!({ "version": 1 }))).unwrap_err();
            assert!(err.contains("\"sites\" array"));
            assert!(
                !registry.exists(),
                "rejected save must not create the registry file"
            );
            run(ipc::save_sites(payload("Recovered"))).unwrap();
            assert_eq!(
                read_sites_internal(&registry).unwrap(),
                payload("Recovered")
            );
        }
    }
}
