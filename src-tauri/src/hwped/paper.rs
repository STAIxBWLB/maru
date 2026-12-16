mod anonymize;
mod assets;
mod export;

pub(super) use anonymize::anonymize_now;
pub use anonymize::HwpedPaperAnonymize;
pub use assets::HwpedPaperAsset;
pub(super) use export::export_now;
pub use export::HwpedExport;

use super::{
    ensure_version, hwp_bin, invalidate_version, parse_version, private_temp_dir, run_hwp,
    stage_document, stage_io_error, CliRun, HwpedDocumentRef, BASE64, STDOUT_LIMIT,
};
use base64::Engine as _;
use serde::Serialize;
use serde_json::Value;
use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

pub(super) const EXPORT_FORMATS: &[&str] = &["pdf", "hwp"];
const INSPECT_MIN: (u64, u64, u64) = (2, 5, 0);
const PAPER_MIN: (u64, u64, u64) = (2, 6, 0);
const BUILD_MAX: (u64, u64, u64) = (3, 0, 0);
const OUTPUT_LIMIT: u64 = STDOUT_LIMIT as u64;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HwpedPaperBuild {
    name: String,
    data_base64: String,
    report: Value,
}

pub(super) fn methods(version: &str) -> Vec<&'static str> {
    match parse_version(version.as_bytes()) {
        Some(version) if (PAPER_MIN..BUILD_MAX).contains(&version) => {
            vec!["inspect", "build", "anonymize"]
        }
        Some(version) if version >= PAPER_MIN => vec!["inspect", "anonymize"],
        Some(version) if version >= INSPECT_MIN => vec!["inspect"],
        _ => Vec::new(),
    }
}

pub(super) fn export_formats(version: &str) -> Vec<&'static str> {
    if parse_version(version.as_bytes()).is_some_and(|v| v >= PAPER_MIN) {
        EXPORT_FORMATS.to_vec()
    } else {
        Vec::new()
    }
}

fn engine(method: &str) -> Result<PathBuf, String> {
    let bin = hwp_bin()?;
    // A failed version probe can include raw stderr and the executable path.
    let version = ensure_version(&bin).map_err(|_| {
        "hwp_version: unable to verify a stable agent-hwp release. Check MARU_HWP_BIN and ahwp --version, then retry.".to_string()
    })?;
    let supported = if method == "export" {
        !export_formats(&version).is_empty()
    } else {
        methods(&version).contains(&method)
    };
    if !supported {
        let required = match method {
            "inspect" => ">= 2.5.0",
            "build" => ">= 2.6.0 and < 3.0.0",
            _ => ">= 2.6.0",
        };
        return Err(format!("hwp_version: {method} requires stable agent-hwp {required}, detected {version}. Install a compatible agent-hwp or set MARU_HWP_BIN and restart Maru, then retry."));
    }
    Ok(bin)
}

fn stage(
    document: &HwpedDocumentRef,
    root: Option<&str>,
) -> Result<(tempfile::TempDir, PathBuf), String> {
    let temp = private_temp_dir(None, Some("maru-paper-"))
        .map_err(|err| stage_io_error("create private paper staging directory", err))?;
    let input = stage_document(temp.path(), document, root)?;
    Ok((temp, input))
}

// Engine failure text can quote author names, manuscript content and host paths.
// Return only the cause class and recovery advice, including on spawn failure.
fn run_checked(
    bin: &Path,
    args: &[OsString],
    action: &str,
    accepted: &[i32],
) -> Result<CliRun, String> {
    let run = run_hwp(bin, args).map_err(|error| {
        if error.starts_with("hwp_spawn_failed:") {
            format!("hwp_spawn_failed: could not start ahwp {action}. Check the agent-hwp installation and permissions, then retry.")
        } else if error.starts_with("hwp_timeout:") || error.starts_with("hwp_aborted:") {
            format!("{error}. Check the document with ahwp info and retry.")
        } else {
            error
        }
    })?;
    if !accepted.contains(&run.code) {
        invalidate_version(bin);
        return Err(format!("hwp_failed: ahwp {action} failed (exit {}). Check the document with ahwp info and the selected agent-hwp version, then retry.", run.code));
    }
    Ok(run)
}

pub(super) fn worker_error(method: &str, error: tauri::Error) -> String {
    let cause = match error {
        tauri::Error::JoinError(error) if error.is_cancelled() => "worker_cancelled",
        tauri::Error::JoinError(error) if error.is_panic() => "worker_panicked",
        _ => "worker_failed",
    };
    format!("hwped_task_failed: paper {method} worker did not complete ({cause}); retry the operation. If it repeats, restart Maru and check the application diagnostics.")
}

fn parse_json(stdout: &[u8], method: &str) -> Result<Value, String> {
    serde_json::from_slice(stdout).map_err(|err| {
        format!("hwp_parse_failed: ahwp paper {method} returned invalid JSON at line {}, column {}; check the installed agent-hwp version and retry.", err.line(), err.column())
    })
}

pub(super) fn inspect_now(
    document: HwpedDocumentRef,
    workspace_root: Option<String>,
) -> Result<Value, String> {
    let bin = engine("inspect")?;
    let (_temp, input) = stage(&document, workspace_root.as_deref())?;
    let args = [
        "paper".into(),
        "inspect".into(),
        input.into_os_string(),
        "--json".into(),
    ];
    parse_json(
        &run_checked(&bin, &args, "paper inspect", &[0])?.stdout,
        "inspect",
    )
}

fn validate_map(map: &Value) -> Result<(), String> {
    if map.get("contract").and_then(Value::as_str) != Some("paper-map-v1") {
        return Err("hwped_bad_request: The paper map must be a paper-map-v1 object. Inspect the template again and retry.".to_string());
    }
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|err| stage_io_error("write private paper input", err))
}

fn document_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        Some("hwp")
    } else if bytes.starts_with(&[b'P', b'K', 3, 4]) {
        Some("hwpx")
    } else {
        None
    }
}

// The -o extension selects the writer in agent-hwp #815. A staged filename
// can come from the editor, so choose the writer from the template bytes.
fn template_extension(template: &Path) -> Result<&'static str, String> {
    if !template.is_file() {
        return Err("hwped_bad_request: The source document is not a readable file. Select an HWP or HWPX file and retry.".to_string());
    }
    let mut header = Vec::with_capacity(8);
    std::fs::File::open(template)
        .and_then(|file| file.take(8).read_to_end(&mut header))
        .map_err(|err| format!("hwp_stage_failed: cannot read the document header ({:?}). Check the template's read permissions and retry.", err.kind()))?;
    document_extension(&header).ok_or_else(|| {
        "hwped_bad_request: Unknown document format. Select an HWP or HWPX file and retry."
            .to_string()
    })
}

fn read_output(path: &Path, action: &str) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("hwp_parse_failed: ahwp {action} succeeded without writing a document. Check the installed agent-hwp version and retry.")
        } else {
            stage_io_error("open document output", err)
        }
    })?;
    let mut bytes = Vec::new();
    file.take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| stage_io_error("read document output", err))?;
    if bytes.len() as u64 > OUTPUT_LIMIT {
        return Err(
            "hwp_output_limit: The output exceeds 32 MiB. Reduce the document size and retry."
                .to_string(),
        );
    }
    Ok(bytes)
}

pub(super) fn build_now(
    template: HwpedDocumentRef,
    map: Value,
    manuscript: String,
    variant: String,
    assets: Option<Vec<HwpedPaperAsset>>,
    workspace_root: Option<String>,
) -> Result<HwpedPaperBuild, String> {
    if !matches!(variant.as_str(), "review" | "final") {
        return Err(
            "hwped_bad_request: Unknown paper build variant. Select review or final and retry."
                .to_string(),
        );
    }
    validate_map(&map)?;
    let assets = assets::validate(&manuscript, assets.unwrap_or_default())?;
    let bin = engine("build")?;
    let (temp, template) = stage(&template, workspace_root.as_deref())?;
    let dir = temp.path();
    for (name, bytes) in assets {
        write_private(&dir.join(name), &bytes)?;
    }
    let map_path = dir.join("paper-map.json");
    let manuscript_path = dir.join("manuscript.md");
    let output = dir.join(format!("paper-build.{}", template_extension(&template)?));
    write_private(&map_path, map.to_string().as_bytes())?;
    write_private(&manuscript_path, manuscript.as_bytes())?;
    let args = [
        "paper".into(),
        "build".into(),
        "--template".into(),
        template.into_os_string(),
        "--map".into(),
        map_path.into_os_string(),
        "--from".into(),
        manuscript_path.into_os_string(),
        "-o".into(),
        output.clone().into_os_string(),
        "--variant".into(),
        variant.into(),
        "--report".into(),
    ];
    let report = parse_json(
        &run_checked(&bin, &args, "paper build", &[0])?.stdout,
        "build",
    )?;
    let bytes = read_output(&output, "paper build")?;
    // ahwp 2.6.0 and 2.7.0 write CFB even for a requested .hwpx output.
    let ext = document_extension(&bytes).ok_or_else(|| {
        "hwp_parse_failed: ahwp paper build produced an unknown document format. Check the installed agent-hwp version and retry.".to_string()
    })?;
    Ok(HwpedPaperBuild {
        name: format!("paper-build.{ext}"),
        data_base64: BASE64.encode(bytes),
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(unix)]
    #[test]
    fn paper_image_references_are_refused_before_engine_lookup() {
        let fixture = crate::hwped::persistence::tests::Fixture::new();
        let marker = fixture.bin.with_extension("called");
        crate::test_support::write_executable_fixture(
            &fixture.bin,
            r#"#!/bin/sh
touch "$0.called"
exit 2
"#,
            0o755,
        )
        .unwrap();
        for manuscript in [
            "![](/etc/hosts)",
            "![caption][label]",
            "<img src='x.png'>",
            "<p><x:img src='x.png'>",
            "< X:ImG\n src='x.png'>",
        ] {
            for assets in [
                None,
                Some(vec![HwpedPaperAsset {
                    name: "x.png".into(),
                    data_base64: BASE64.encode([137, 80, 78, 71, 13, 10, 26, 10]),
                }]),
            ] {
                let error = build_now(
                    HwpedDocumentRef {
                        name: "template.hwp".into(),
                        path: None,
                        data_base64: None,
                    },
                    json!({"contract": "paper-map-v1"}),
                    manuscript.into(),
                    "review".into(),
                    assets,
                    None,
                )
                .unwrap_err();
                assert!(error.starts_with("hwped_bad_request:"), "{error}");
                assert!(!marker.exists(), "engine invoked for {manuscript}");
            }
        }
        assert!(assets::validate("Text with <image> in it.", vec![]).is_ok());
    }

    #[test]
    fn paper_output_name_uses_full_cfb_or_zip_signature() {
        assert_eq!(
            document_extension(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]).unwrap(),
            "hwp"
        );
        assert_eq!(document_extension(&[b'P', b'K', 3, 4]).unwrap(), "hwpx");
        assert!(document_extension(&[0xd0, 0xcf, 0x11, 0xe0]).is_none());
        assert!(document_extension(b"unknown").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn paper_build_requests_the_template_container_but_names_the_result_from_bytes() {
        let fixture = crate::hwped::persistence::tests::Fixture::new();
        // The engine always writes the supplied bytes, ignoring the -o extension.
        let script = r#"#!/bin/sh
set -eu
if [ "$1" = "--version" ]; then echo 'ahwp 2.6.0'; exit 0; fi
[ "$1 $2" = "paper build" ] || exit 2
while [ "$1" != "-o" ]; do shift; done
cp "$0.result" "$2"
printf '{"output":"%s"}' "$(basename "$2")"
"#;
        crate::test_support::write_executable_fixture(&fixture.bin, script, 0o755).unwrap();
        let output = fixture.bin.with_extension("result");
        let build = |template: &[u8]| {
            build_now(
                HwpedDocumentRef {
                    name: "template.hwpx".into(),
                    path: None,
                    data_base64: Some(BASE64.encode(template)),
                },
                json!({"contract": "paper-map-v1"}),
                "Text".into(),
                "review".into(),
                None,
                None,
            )
        };
        let cfb: &[u8] = &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
        let zip: &[u8] = &[b'P', b'K', 3, 4];
        let formats = [(cfb, "paper-build.hwp"), (zip, "paper-build.hwpx")];
        for (bytes, name) in formats {
            std::fs::write(&output, bytes).unwrap();
            for (template, requested) in formats {
                let built = build(template).unwrap();
                assert_eq!(built.report, json!({"output": requested}));
                assert_eq!(built.name, name);
                assert_eq!(built.data_base64, BASE64.encode(bytes));
            }
        }
        std::fs::write(&output, b"unknown").unwrap();
        assert!(build(cfb).unwrap_err().starts_with("hwp_parse_failed:"));
        assert!(build(b"unknown")
            .unwrap_err()
            .starts_with("hwped_bad_request:"));
    }

    #[cfg(unix)]
    #[test]
    fn paper_staged_inputs_are_private_and_exclusive() {
        use std::os::unix::fs::PermissionsExt as _;

        let stage = private_temp_dir(None, None).unwrap();
        let path = stage.path().join("input");
        write_private(&path, b"paper input").unwrap();
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(write_private(&path, b"replacement").is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"paper input");
    }
}

#[cfg(all(test, unix))]
#[path = "paper/tests.rs"]
mod contract_tests;
