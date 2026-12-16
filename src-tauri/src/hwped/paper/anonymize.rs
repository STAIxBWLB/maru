use super::{
    document_extension, engine, parse_json, read_output, run_checked, stage, template_extension,
    validate_map, write_private, HwpedDocumentRef, BASE64,
};
use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Value};
use std::ffi::OsString;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HwpedPaperAnonymize {
    name: Option<String>,
    data_base64: Option<String>,
    report: Value,
}

// The client validates the detailed finding schema. Check the fields that
// determine whether a file may leave the host, and omit the engine's paths.
pub(super) fn checked_report(
    stdout: &[u8],
    code: i32,
    copy: bool,
    count: usize,
) -> Result<Value, String> {
    let mut report = parse_json(stdout, "anonymize")?;
    let invalid = || {
        "hwp_parse_failed: inconsistent anonymize-report-v1 result. Check the document, author list and agent-hwp version, then retry.".to_string()
    };
    let clean = report["clean"].as_bool().ok_or_else(invalid)?;
    let findings = report["findings"].as_array().ok_or_else(invalid)?;
    let unresolved = report["unresolved_roles"].as_array().ok_or_else(invalid)?;
    let scrubbed = report.get("scrubbed").ok_or_else(invalid)?;
    let valid_scrub = if copy && clean {
        scrubbed["deleted_paragraphs"].is_u64()
            && scrubbed["removed_strings"].is_u64()
            && scrubbed.get("metadata").is_some()
    } else {
        scrubbed.is_null()
    };
    if report["contract"] != "anonymize-report-v1"
        || report["needles"].as_u64() != Some(count as u64)
        || !matches!((code, clean), (0, true) | (1, false))
        || clean != (findings.is_empty() && unresolved.is_empty())
        || !valid_scrub
    {
        return Err(invalid());
    }
    report
        .as_object_mut()
        .ok_or_else(invalid)?
        .retain(|key, _| {
            matches!(
                key.as_str(),
                "contract" | "needles" | "unresolved_roles" | "scrubbed" | "findings" | "clean"
            )
        });
    Ok(report)
}

pub(in crate::hwped) fn anonymize_now(
    document: HwpedDocumentRef,
    map: Option<Value>,
    names: Vec<String>,
    copy: bool,
    workspace_root: Option<String>,
) -> Result<HwpedPaperAnonymize, String> {
    if let Some(map) = &map {
        validate_map(map)?;
    }
    let bin = engine("anonymize")?;
    let (temp, input) = stage(&document, workspace_root.as_deref())?;
    let dir = temp.path();
    let mut args: Vec<OsString> = vec!["paper".into(), "anonymize".into()];
    if let Some(map) = map {
        let path = dir.join("paper-map.json");
        write_private(&path, map.to_string().as_bytes())?;
        args.extend(["--map".into(), path.into_os_string()]);
    }
    if !names.is_empty() {
        // JSON is valid YAML and preserves embedded quotes and line breaks.
        // Never send identifiers in argv or echo engine diagnostics.
        let authors: Vec<_> = names.iter().map(|name| json!({"name":name})).collect();
        let front = format!("---\n{}\n---\n", json!({"authors":authors}));
        let path = dir.join("authors.md");
        write_private(&path, front.as_bytes())?;
        args.extend(["--from".into(), path.into_os_string()]);
    }
    let output = if copy {
        let path = dir.join(format!("blind-review.{}", template_extension(&input)?));
        args.extend(["-o".into(), path.clone().into_os_string()]);
        Some(path)
    } else {
        None
    };
    args.extend(["--json".into(), input.into_os_string()]);
    let result = run_checked(&bin, &args, "paper anonymize", &[0, 1])?;
    let report = checked_report(&result.stdout, result.code, copy, names.len())?;
    let (name, data_base64) = match output {
        Some(path) if !report["scrubbed"].is_null() => {
            let bytes = read_output(&path, "paper anonymize")?;
            let ext = document_extension(&bytes).ok_or_else(|| {
                "hwp_parse_failed: the blind-review copy is neither HWP nor HWPX. Check the document with ahwp info and retry.".to_string()
            })?;
            (
                Some(format!("blind-review.{ext}")),
                Some(BASE64.encode(bytes)),
            )
        }
        _ => (None, None),
    };
    Ok(HwpedPaperAnonymize {
        name,
        data_base64,
        report,
    })
}
