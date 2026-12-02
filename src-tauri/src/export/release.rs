//! Read-only provenance for a release snapshot. The caller supplies the
//! workspace; the manifest cannot choose a different read root.
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::manifest::{load_manifest, ExportOutputStatus};
use crate::artifact_checks::validate_export_artifact;

const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ARTIFACT_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseFile {
    pub path: String,
    pub modified_at: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseExportEvidence {
    pub manifest_path: String,
    pub source: Option<ReleaseFile>,
    pub source_sha256: String,
    pub outputs: Vec<ReleaseExportOutput>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseExportOutput {
    pub file: ReleaseFile,
    pub verification: &'static str,
}

fn input_error(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn scoped_file(root: &Path, path: &Path) -> io::Result<Option<PathBuf>> {
    if path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(input_error(
            "release_path_invalid: choose an artifact inside the selected workspace",
        ));
    }
    match root.join(path).canonicalize() {
        Ok(path) if path.starts_with(root) && path.is_file() => Ok(Some(path)),
        Ok(_) => Err(input_error(
            "release_file_outside_workspace: choose a regular file in the selected workspace",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn inspect(path: &Path) -> io::Result<ReleaseFile> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_ARTIFACT_BYTES {
        return Err(input_error(
            "release_artifact_too_large: inspect this export in Studio",
        ));
    }
    let mut hash = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = [0_u8; 32 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > MAX_ARTIFACT_BYTES {
            return Err(input_error(
                "release_artifact_too_large: inspect this export in Studio",
            ));
        }
        hash.update(&buffer[..count]);
    }
    let modified_at = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis();
    Ok(ReleaseFile {
        path: path.to_string_lossy().into_owned(),
        modified_at: u64::try_from(modified_at).map_err(io::Error::other)?,
        sha256: format!("{:x}", hash.finalize()),
    })
}

pub(crate) fn read_release_file(root: &Path, path: &Path) -> io::Result<Option<ReleaseFile>> {
    scoped_file(&root.canonicalize()?, path)?
        .as_deref()
        .map(inspect)
        .transpose()
}

pub(crate) fn read_release_export(
    root: &Path,
    manifest: &Path,
) -> io::Result<ReleaseExportEvidence> {
    let root = root.canonicalize()?;
    let manifest_path = scoped_file(&root, manifest)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "release_manifest_missing: render the document in Studio again",
        )
    })?;
    if manifest_path.metadata()?.len() > MAX_MANIFEST_BYTES {
        return Err(input_error(
            "release_manifest_too_large: render the document in Studio again",
        ));
    }
    let manifest = load_manifest(&manifest_path)?;
    let source = scoped_file(&root, Path::new(&manifest.source))?
        .as_deref()
        .map(inspect)
        .transpose()?;

    let mut outputs = Vec::new();
    for output in &manifest.outputs {
        if !matches!(output.status, ExportOutputStatus::Ready) {
            continue;
        }
        let Some(path) = scoped_file(&root, Path::new(&output.path))? else {
            continue;
        };
        let file = inspect(&path)?;
        let matches_digest = output.sha256.as_deref() == Some(&file.sha256);
        let valid = matches_digest
            && !validate_export_artifact(&path, output.format.extension())
                .iter()
                .any(|check| check.status == "fail");
        let verification = if valid { "passed" } else { "blocking" };
        outputs.push(ReleaseExportOutput { file, verification });
    }
    Ok(ReleaseExportEvidence {
        manifest_path: manifest_path.to_string_lossy().into_owned(),
        source,
        source_sha256: manifest.source_sha256,
        outputs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::manifest::{plan_bundle, save_manifest, ExportFormat};
    use std::fs;

    #[test]
    fn release_evidence_reads_current_artifacts_and_keeps_source_digest() {
        let work = tempfile::tempdir().unwrap();
        let root = work.path();
        fs::write(root.join("report.md"), "# Earlier report").unwrap();
        let (manifest_path, manifest) =
            plan_bundle(root, "report.md", &[ExportFormat::Hwpx], None).unwrap();
        fs::create_dir_all(manifest_path.parent().unwrap()).unwrap();
        save_manifest(&manifest_path, &manifest).unwrap();
        let json_before = fs::read(&manifest_path).unwrap();
        fs::write(root.join("report.md"), "# Revised report").unwrap();

        let evidence = read_release_export(root, &manifest_path).unwrap();
        assert_eq!(evidence.source_sha256, manifest.source_sha256);
        assert_ne!(evidence.source.unwrap().sha256, evidence.source_sha256);
        assert!(evidence.outputs.is_empty());
        assert_eq!(fs::read(manifest_path).unwrap(), json_before);
    }

    #[test]
    fn release_evidence_rejects_a_manifest_outside_the_workspace() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let manifest_path = outside.path().join("manifest.yaml");
        fs::write(&manifest_path, "unused").unwrap();
        let error = read_release_export(workspace.path(), &manifest_path).unwrap_err();
        assert!(error
            .to_string()
            .starts_with("release_file_outside_workspace:"));
    }
}
