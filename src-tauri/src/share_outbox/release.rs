use super::*;
use crate::export::release::{read_release_file, ReleaseFile};
use crate::hwped::{hwp_bin, private_temp_dir, run_hwp_ok};
use chrono::DateTime;
use serde_json::Value;
use std::ffi::OsString;
use std::io::Read;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReleaseCopyEvidence {
    pub receipt: ReleaseReceipt,
    pub staged_copy: Option<StagedCopy>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReleaseReceipt {
    path: String,
    source_path: String,
    source_sha256: String,
    output_path: String,
    recorded_at: i64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StagedCopy {
    #[serde(flatten)]
    file: ReleaseFile,
    staged_at: i64,
    metadata: &'static str,
    protection: Option<Protection>,
    author: Option<String>,
    cleared_fields: Vec<String>,
    masked_fields: Vec<String>,
    error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Protection {
    writable: bool,
    reasons: Vec<String>,
    unclassified: Vec<String>,
}

#[derive(Deserialize)]
struct RedactionReport {
    contract: String,
    protection: Protection,
    metadata: RedactionMetadata,
}

#[derive(Deserialize)]
struct RedactionMetadata {
    cleared: Vec<String>,
    verified: bool,
    #[serde(default)]
    masked: std::collections::BTreeMap<String, u64>,
}

fn read_index(index: &Path) -> Result<String, String> {
    const MAX_RECEIPTS: u64 = 16 * 1024 * 1024;
    let mut text = String::new();
    fs::File::open(index)
        .and_then(|file| file.take(MAX_RECEIPTS + 1).read_to_string(&mut text))
        .map_err(|err| {
            format!(
                "Cannot read Shared Outbox receipts ({:?}); check the configured receipt file",
                err.kind()
            )
        })?;
    if text.len() as u64 > MAX_RECEIPTS {
        return Err(
            "Shared Outbox receipt index exceeds 16 MiB; review the receipt index in Shared Outbox"
                .into(),
        );
    }
    Ok(text)
}

fn matched_receipt(
    work: &Path,
    export: &ReleaseFile,
) -> Result<Option<(PathBuf, ReleaseReceipt)>, String> {
    let yaml = load_yaml(work)?;
    let Some(map) = yaml.as_ref().and_then(share_outbox_mapping) else {
        return Ok(None);
    };
    let Some((_, configured_root, true)) =
        string_field(map, "root").and_then(|root| resolve_root(work, &root))
    else {
        return Ok(None);
    };
    let Some(root) = configured_root
        .canonicalize()
        .ok()
        .filter(|root| root.starts_with(work) && root != work)
    else {
        return Ok(None);
    };
    let receipts = map
        .get(YamlValue::String("paths".into()))
        .and_then(YamlValue::as_mapping)
        .and_then(|map| string_field(map, "receipts"))
        .unwrap_or_else(|| DEFAULT_RECEIPTS.into());
    validate_receipts_fragment(&receipts)?;
    let Some(index) = root
        .join(receipts)
        .canonicalize()
        .ok()
        .filter(|path| path.starts_with(&root) && path.is_file())
    else {
        return Ok(None);
    };
    let (receipts, _) = parse_receipts(&read_index(&index)?);
    let export_path = Path::new(&export.path);
    Ok(receipts
        .into_iter()
        .filter_map(|receipt| {
            if receipt.schema.as_deref() != Some("share-outbox-receipt/v1") {
                return None;
            }
            let digest = receipt.source_sha256?;
            if digest.strip_prefix("sha256:").unwrap_or(&digest) != export.sha256
                || Path::new(&receipt.source?).canonicalize().ok()?.as_path() != export_path
            {
                return None;
            }
            // The producer records whole seconds, while artifact mtimes have milliseconds.
            let recorded_at = DateTime::parse_from_rfc3339(&receipt.created_at)
                .ok()?
                .timestamp_millis()
                .checked_add(999)?;
            let output = PathBuf::from(receipt.output);
            if !output.is_absolute()
                || output
                    .components()
                    .any(|part| matches!(part, std::path::Component::ParentDir))
                || fs::symlink_metadata(&output)
                    .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                return None;
            }
            let parent = output.parent()?.canonicalize().ok()?;
            let target = parent.join(output.file_name()?);
            if !target.starts_with(&root) || target == index || target == export_path {
                return None;
            }
            Some(ReleaseReceipt {
                path: index.to_string_lossy().into_owned(),
                source_path: export.path.clone(),
                source_sha256: export.sha256.clone(),
                output_path: target.to_string_lossy().into_owned(),
                recorded_at,
            })
        })
        .max_by_key(|receipt| receipt.recorded_at)
        .map(|receipt| (root, receipt)))
}

fn is_hwp(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("hwp") || extension.eq_ignore_ascii_case("hwpx")
        })
}

fn process_metadata(
    bin: &Path,
    input: &Path,
    output: &Path,
    dry_run: bool,
) -> Result<RedactionReport, String> {
    let report = output.with_extension("report.json");
    let mut args: Vec<OsString> = ["redact", "--metadata-only", "--verify", "--report"]
        .map(Into::into)
        .into();
    args.push(report.as_os_str().into());
    args.push("--output".into());
    args.push(output.as_os_str().into());
    if dry_run {
        args.push("--dry-run".into());
    }
    args.push(input.as_os_str().into());
    run_hwp_ok(bin, &args, None)?;
    let report = fs::read(report)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<RedactionReport>(&bytes).ok());
    report.filter(|report| report.contract == "hwp-redact-report-v1" && report.metadata.verified && report.protection.writable)
        .ok_or_else(|| "ahwp did not report verified metadata and a writable document; update ahwp or use an unprotected copy".into())
}

fn inspect_metadata(path: &Path, staged: &mut StagedCopy) -> Result<(), String> {
    let bin = hwp_bin()?;
    let info = run_hwp_ok(
        &bin,
        &["info".into(), "--json".into(), path.as_os_str().into()],
        None,
    )?;
    let info: Value = serde_json::from_slice(&info)
        .map_err(|_| "Cannot read ahwp metadata; update ahwp and retry".to_string())?;
    staged.author = info
        .pointer("/metadata/author")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && *value != "hwp-cli")
        .map(str::to_owned);
    staged.protection = info
        .get("protection")
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    if !staged
        .protection
        .as_ref()
        .is_some_and(|protection| protection.writable)
    {
        staged.metadata = "sealed";
        return Ok(());
    }
    let dir = private_temp_dir(None, Some("maru-outbox-")).map_err(|err| {
        format!(
            "Cannot stage a private metadata check ({:?}); check available temporary storage",
            err.kind()
        )
    })?;
    let name = path
        .file_name()
        .ok_or("Missing staged file name; prepare a new copy")?;
    let report = process_metadata(&bin, path, &dir.path().join(name), true)?;
    staged.cleared_fields = report.metadata.cleared;
    staged.masked_fields = report
        .metadata
        .masked
        .into_iter()
        .filter_map(|(field, count)| (count > 0).then_some(field))
        .collect();
    staged.metadata = if staged.cleared_fields.is_empty()
        && staged.masked_fields.is_empty()
        && staged.author.is_none()
    {
        "passed"
    } else {
        "personalFields"
    };
    Ok(())
}

pub(crate) fn inspect_release_copy(
    work: &Path,
    export: &ReleaseFile,
) -> Result<Option<ReleaseCopyEvidence>, String> {
    let Some((root, receipt)) = matched_receipt(work, export)? else {
        return Ok(None);
    };
    let path = Path::new(&receipt.output_path);
    let staged_copy = read_release_file(&root, path)
        .map_err(|err| {
            format!(
                "Cannot inspect the staged copy ({:?}); refresh Shared Outbox",
                err.kind()
            )
        })?
        .map(|file| {
            let mut staged = StagedCopy {
                file,
                staged_at: receipt.recorded_at,
                metadata: "unchecked",
                protection: None,
                author: None,
                cleared_fields: Vec::new(),
                masked_fields: Vec::new(),
                error: None,
            };
            if is_hwp(path) {
                staged.error = inspect_metadata(path, &mut staged).err();
            }
            staged
        });
    Ok(Some(ReleaseCopyEvidence {
        receipt,
        staged_copy,
    }))
}

pub(super) fn redact_release_copy(
    work_path: &str,
    source: &str,
    digest: &str,
) -> Result<String, String> {
    redact_release_copy_with(work_path, source, digest, hwp_bin)
}

fn redact_release_copy_with(
    work_path: &str,
    source: &str,
    digest: &str,
    engine: impl FnOnce() -> Result<PathBuf, String>,
) -> Result<String, String> {
    let work = resolve_inside_vault(work_path, ".")?;
    let export = read_release_file(&work, Path::new(source))
        .ok()
        .flatten()
        .ok_or("Cannot find the export; render the document again")?;
    let (root, receipt) = matched_receipt(&work, &export)?
        .ok_or("No receipt matches the current export; prepare a new staged copy")?;
    let path = Path::new(&receipt.output_path);
    if !is_hwp(path) {
        return Err("Metadata removal requires an HWP or HWPX staged copy".into());
    }
    let request = PathTransactionRequest::new([
        workspace_config_path(&work),
        root.clone(),
        PathBuf::from(&export.path),
    ])?
    .require_parent(&work)?
    .with_workspace_registry()?;
    with_path_transactions(request, |lease| {
        assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Share)?;
        let current_export = read_release_file(&work, Path::new(source)).ok().flatten();
        let current_copy = read_release_file(&root, path).ok().flatten();
        if !current_export
            .is_some_and(|current| current.sha256 == export.sha256 && current.path == export.path)
            || !current_copy.is_some_and(|current| {
                current.sha256 == digest
                    && current.sha256 == export.sha256
                    && current.path == receipt.output_path
            })
            || !matched_receipt(&work, &export)?.is_some_and(|(_, latest)| {
                latest.output_path == receipt.output_path && latest.path == receipt.path
            })
        {
            return Err(
                "Staged copy or receipt changed; refresh Studio or stage the export again".into(),
            );
        }
        let dir = private_temp_dir(None, Some("maru-outbox-")).map_err(|err| {
            format!(
                "Cannot prepare private metadata staging ({:?}); check temporary storage",
                err.kind()
            )
        })?;
        let rewritten = dir.path().join(
            path.file_name()
                .ok_or("Missing staged file name; prepare a new copy")?,
        );
        let bin = engine()?;
        process_metadata(&bin, path, &rewritten, false)?;
        let bytes = fs::read(&rewritten).map_err(|err| {
            format!(
                "Cannot read the redacted copy ({:?}); retry metadata removal",
                err.kind()
            )
        })?;
        lease.before_effect()?;
        if !read_release_file(&root, path)
            .ok()
            .flatten()
            .is_some_and(|current| current.sha256 == digest && current.path == receipt.output_path)
        {
            return Err("Staged copy changed during redaction; refresh Studio and retry".into());
        }
        write_atomic(path, &bytes)?;
        Ok(receipt.output_path.clone())
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn receipt_fixture(work: &Path) -> (PathBuf, PathBuf, ReleaseFile) {
        let root = work.join("shared");
        let state = root.join("_state");
        fs::create_dir_all(&state).unwrap();
        fs::write(
            workspace_config_path(work),
            "share_outbox:\n  root: shared\n",
        )
        .unwrap();
        let source = work.join("export.hwpx");
        let output = root.join("copy.hwpx");
        fs::write(&source, b"original with personal metadata").unwrap();
        fs::copy(&source, &output).unwrap();
        let export = read_release_file(work, &source).unwrap().unwrap();
        let receipt = serde_json::json!({
            "schema": "share-outbox-receipt/v1",
            "source": source, "output": output,
            "created_at": "2026-12-03T15:00:00+09:00",
            "sha256": format!("sha256:{}", export.sha256)
        });
        let index = state.join("index.jsonl");
        fs::write(&index, format!("{receipt}\n")).unwrap();
        (index, output, export)
    }

    #[test]
    fn installs_only_the_staged_copy_with_an_explicit_writable_verdict() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let dir = private_temp_dir(None, Some("maru-outbox-test-")).unwrap();
        let work = dir.path().canonicalize().unwrap();
        let (_, copy, export) = receipt_fixture(&work);
        let bin = work.join("ahwp");
        let script = |protection: &str| {
            format!(
                r#"#!/bin/sh
set -eu
test "$1 $2 $3 $4" = 'redact --metadata-only --verify --report'
test "$6" = '--output'
test "$7" != "$8"
printf '%s' 'rewritten copy' > "$7"
cat > "$5" <<'REPORT'
{{"contract":"hwp-redact-report-v1","metadata":{{"verified":true,"cleared":["author","last_saved_by"]}}{protection}}}
REPORT
"#
            )
        };
        let run = || {
            redact_release_copy_with(
                &work.to_string_lossy(),
                &export.path,
                &export.sha256,
                || Ok(bin.clone()),
            )
        };
        for protection in [
            "",
            r#","protection":{"writable":false,"reasons":["signed"],"unclassified":[]}"#,
        ] {
            crate::test_support::write_executable_fixture(&bin, &script(protection), 0o755)
                .unwrap();
            assert!(run().is_err());
            assert_eq!(fs::read(&copy).unwrap(), b"original with personal metadata");
        }
        let writable = r#","protection":{"writable":true,"reasons":[],"unclassified":[]}"#;
        crate::test_support::write_executable_fixture(&bin, &script(writable), 0o755).unwrap();
        assert_eq!(Path::new(&run().unwrap()), copy);
        assert_eq!(
            fs::read(&export.path).unwrap(),
            b"original with personal metadata"
        );
        assert_eq!(fs::read(&copy).unwrap(), b"rewritten copy");
    }

    #[test]
    fn receipt_matches_the_current_export_path_and_digest() {
        let dir = private_temp_dir(None, Some("maru-outbox-test-")).unwrap();
        let work = dir.path().canonicalize().unwrap();
        let (index, output, mut export) = receipt_fixture(&work);
        let (_, found) = matched_receipt(&work, &export).unwrap().unwrap();
        assert_eq!(Path::new(&found.output_path), output);
        export.sha256 = "invalid".into();
        assert!(matched_receipt(&work, &export).unwrap().is_none());
        fs::remove_file(index).unwrap();
        assert!(matched_receipt(&work, &export).unwrap().is_none());
    }
}
