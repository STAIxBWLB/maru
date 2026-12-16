use super::{
    document_extension, engine, read_output, run_checked, stage, HwpedDocumentRef, BASE64,
};
use crate::hwped::{report_paths::without_paths, safe_output_name};
use base64::Engine as _;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HwpedExport {
    name: String,
    data_base64: String,
    warnings: Vec<String>,
}

fn export_name(source: &str, format: &str) -> String {
    let leaf = source.rsplit(['/', '\\']).next().unwrap_or_default();
    let safe = safe_output_name(leaf, ".hwpx");
    let stem = safe
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .filter(|stem| !stem.trim_matches('.').is_empty())
        .unwrap_or("document");
    format!("{stem}.{format}")
}

fn warnings(stderr: &str, input: &Path, dir: &Path) -> Vec<String> {
    let input = input.to_string_lossy();
    let dir = dir.to_string_lossy();
    stderr
        .lines()
        .filter_map(|line| {
            let message = line
                .strip_prefix("ahwp: warning:")
                .or_else(|| line.strip_prefix("ahwp: 경고:"))?;
            // Also catch an unquoted source after '=' or one containing spaces.
            Some(without_paths(
                &message.trim().replace(input.as_ref(), "<path>"),
                &dir,
            ))
        })
        .collect()
}

pub(in crate::hwped) fn export_now(
    document: HwpedDocumentRef,
    format: String,
    workspace_root: Option<String>,
) -> Result<HwpedExport, String> {
    if !super::EXPORT_FORMATS.contains(&format.as_str()) {
        return Err(
            "hwped_bad_request: unsupported export format. Select PDF or HWP and retry."
                .to_string(),
        );
    }
    let bin = engine("export")?;
    let (temp, input) = stage(&document, workspace_root.as_deref())?;
    let output = temp.path().join(format!("export.{format}"));
    let args = [
        "convert".into(),
        input.as_os_str().to_owned(),
        "-o".into(),
        output.clone().into_os_string(),
    ];
    let result = run_checked(&bin, &args, "convert", &[0])?;
    let bytes = read_output(&output, "convert")?;
    let matches = match format.as_str() {
        "pdf" => bytes.starts_with(b"%PDF-"),
        "hwp" => document_extension(&bytes) == Some("hwp"),
        _ => false,
    };
    if !matches {
        return Err(format!("hwp_parse_failed: ahwp convert did not write a {format} document. Check the source with ahwp info and retry."));
    }
    Ok(HwpedExport {
        name: export_name(&document.name, &format),
        data_base64: BASE64.encode(bytes),
        warnings: warnings(&result.stderr, &input, temp.path()),
    })
}
