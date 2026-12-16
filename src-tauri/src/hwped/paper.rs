use super::{
    edit_stage_dir, ensure_version, hwp_bin, parse_version, private_temp_dir, run_hwp_feature_ok,
    stage_document, stage_io_error, HwpedDocumentRef, BASE64, STDOUT_LIMIT,
};
use base64::Engine as _;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::sync::LazyLock;

const INSPECT_MIN: (u64, u64, u64) = (2, 5, 0);
const BUILD_MIN: (u64, u64, u64) = (2, 6, 0);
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
        Some(version) if (BUILD_MIN..BUILD_MAX).contains(&version) => vec!["inspect", "build"],
        Some(version) if version >= INSPECT_MIN => vec!["inspect"],
        _ => Vec::new(),
    }
}

fn require_method(version: &str, method: &str, required: &str) -> Result<(), String> {
    if methods(version).contains(&method) {
        Ok(())
    } else {
        Err(format!("hwp_version: paper {method} requires agent-hwp {required}; detected {version}. Install a compatible agent-hwp or set MARU_HWP_BIN and restart Maru, then retry."))
    }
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
    let bin = hwp_bin()?;
    require_method(&ensure_version(&bin)?, "inspect", ">= 2.5.0")?;
    let temp = private_temp_dir(None, Some("maru-paper-"))
        .map_err(|err| stage_io_error("create private paper staging directory", err))?;
    let stage = edit_stage_dir(temp.path())?;
    let input = stage_document(Path::new(&stage), &document, workspace_root.as_deref())?;
    let args = [
        "paper".into(),
        "inspect".into(),
        input.into_os_string(),
        "--json".into(),
    ];
    parse_json(&run_hwp_feature_ok(&bin, &args, Some(&stage))?, "inspect")
}

fn validate_build(map: &Value, manuscript: &str, variant: &str) -> Result<(), String> {
    // Match the server's image guard until the engine supports rooted images.
    static HTML_IMAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i:<\s*(?:[^\s<>/:]+:)?img(?-u:\b))").unwrap());
    if manuscript.contains("![") || HTML_IMAGE.is_match(manuscript) {
        return Err("hwped_bad_request: Image references are not supported yet in a paper build. Remove them and retry.".to_string());
    }
    if !matches!(variant, "review" | "final") {
        return Err(
            "hwped_bad_request: Unknown paper build variant. Select review or final and retry."
                .to_string(),
        );
    }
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
        .map_err(|err| stage_io_error("write private paper build input", err))
}

fn output_name(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        Some("paper-build.hwp")
    } else if bytes.starts_with(&[b'P', b'K', 3, 4]) {
        Some("paper-build.hwpx")
    } else {
        None
    }
}

// The -o extension selects the writer in agent-hwp #815. A staged filename
// can come from the editor, so choose the writer from the template bytes.
fn template_output_name(template: &Path) -> Result<&'static str, String> {
    if !template.is_file() {
        return Err("hwped_bad_request: The paper template is not a readable file. Select an HWP or HWPX file and retry.".to_string());
    }
    let mut header = Vec::with_capacity(8);
    std::fs::File::open(template)
        .and_then(|file| file.take(8).read_to_end(&mut header))
        .map_err(|err| format!("hwp_stage_failed: cannot read the paper template header ({:?}). Check the template's read permissions and retry.", err.kind()))?;
    output_name(&header).ok_or_else(|| {
        "hwped_bad_request: Unknown paper template format. Select an HWP or HWPX template and retry.".to_string()
    })
}

fn read_output(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            "hwp_parse_failed: ahwp paper build succeeded without writing a document. Check the installed agent-hwp version and retry.".to_string()
        } else {
            stage_io_error("open paper build output", err)
        }
    })?;
    let mut bytes = Vec::new();
    file.take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| stage_io_error("read paper build output", err))?;
    if bytes.len() as u64 > OUTPUT_LIMIT {
        return Err("hwp_output_limit: The paper build exceeds 32 MiB. Reduce the template or manuscript size and retry.".to_string());
    }
    Ok(bytes)
}

pub(super) fn build_now(
    template: HwpedDocumentRef,
    map: Value,
    manuscript: String,
    variant: String,
    workspace_root: Option<String>,
) -> Result<HwpedPaperBuild, String> {
    validate_build(&map, &manuscript, &variant)?;
    let bin = hwp_bin()?;
    require_method(&ensure_version(&bin)?, "build", ">= 2.6.0 and < 3.0.0")?;
    let temp = private_temp_dir(None, Some("maru-paper-"))
        .map_err(|err| stage_io_error("create private paper staging directory", err))?;
    let stage = edit_stage_dir(temp.path())?;
    let dir = Path::new(&stage);
    let template = stage_document(dir, &template, workspace_root.as_deref())?;
    let map_path = dir.join("paper-map.json");
    let manuscript_path = dir.join("manuscript.md");
    let requested_name = template_output_name(&template)?;
    let output = dir.join(requested_name);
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
    let report = parse_json(&run_hwp_feature_ok(&bin, &args, Some(&stage))?, "build")?;
    let bytes = read_output(&output)?;
    let name = output_name(&bytes).ok_or_else(|| {
        "hwp_parse_failed: ahwp paper build produced an unknown document format. Check the installed agent-hwp version and retry.".to_string()
    })?;
    if name != requested_name {
        return Err(format!("hwp_parse_failed: The output signature matches {name}, but the template requires {requested_name}. Update agent-hwp or use a template in the returned format, then retry."));
    }
    Ok(HwpedPaperBuild {
        name: name.to_string(),
        data_base64: BASE64.encode(bytes),
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paper_image_references_are_refused_before_engine_lookup() {
        for manuscript in [
            "![](x.png)",
            "![caption][label]",
            "<img src='x.png'>",
            "<p><x:img src='x.png'>",
            "< X:ImG\n src='x.png'>",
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
                None,
            )
            .unwrap_err();
            assert!(error.starts_with("hwped_bad_request:"), "{error}");
            assert!(error.contains("Remove them and retry"), "{error}");
        }
        assert!(validate_build(
            &json!({"contract": "paper-map-v1"}),
            "Text with <image> in it.",
            "final"
        )
        .is_ok());
    }

    #[test]
    fn paper_output_name_uses_full_cfb_or_zip_signature() {
        assert_eq!(
            output_name(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]).unwrap(),
            "paper-build.hwp"
        );
        assert_eq!(
            output_name(&[b'P', b'K', 3, 4]).unwrap(),
            "paper-build.hwpx"
        );
        assert!(output_name(&[0xd0, 0xcf, 0x11, 0xe0]).is_none());
        assert!(output_name(b"unknown").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn paper_build_requests_the_template_container_and_checks_the_result() {
        let fixture = crate::hwped::persistence::tests::Fixture::new();
        // Report the actual -o argument independently of the bytes the engine writes.
        let script = r#"#!/bin/sh
set -eu
if [ "$1" = "--version" ]; then echo 'ahwp 2.7.0'; exit 0; fi
[ "$1 $2" = "paper build" ] || exit 2
while [ "$1" != "-o" ]; do shift; done
cp "$0.result" "$2"
printf '{"output":"%s"}' "$(basename "$2")"
"#;
        crate::test_support::write_executable_fixture(&fixture.bin, script, 0o755).unwrap();
        let build = |template: &[u8], result: &[u8]| {
            std::fs::write(fixture.bin.with_extension("result"), result).unwrap();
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
            )
        };
        let cfb: &[u8] = &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
        let zip: &[u8] = &[b'P', b'K', 3, 4];
        for (template, other, expected) in [
            (cfb, zip, "paper-build.hwp"),
            (zip, cfb, "paper-build.hwpx"),
        ] {
            let built = build(template, template).unwrap();
            assert_eq!(built.report["output"], expected);
            assert_eq!(built.name, expected);
            let error = build(template, other).unwrap_err();
            assert!(error.starts_with("hwp_parse_failed:"), "{error}");
            assert!(error.contains(expected), "{error}");
        }
        assert!(build(cfb, b"unknown")
            .unwrap_err()
            .starts_with("hwp_parse_failed:"));
        assert!(build(b"unknown", zip)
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
