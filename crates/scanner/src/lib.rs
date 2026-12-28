use photoagent_filesystem as fs;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use uuid::Uuid;
#[derive(Debug, Clone)]
pub struct ScannedMedia {
    pub id: Uuid,
    pub root_path: PathBuf,
    pub path: PathBuf,
    pub filename: String,
    pub size_bytes: i64,
    pub mime_type: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub created_at: Option<std::time::SystemTime>,
    pub modified_at: Option<std::time::SystemTime>,
}
#[derive(Debug, Default)]
pub struct ScanResult {
    pub media: Vec<ScannedMedia>,
    pub failures: Vec<String>,
    pub cancelled: bool,
}
pub fn scan_read_only_with_options(
    root: &Path,
    options: &fs::DiscoveryOptions,
    should_continue: impl Fn() -> bool,
    mut on_progress: impl FnMut(usize),
) -> Result<ScanResult, fs::FsError> {
    let mut result = ScanResult::default();
    let mut candidates = Vec::new();
    let mut discovered = 0usize;
    let (failures, cancelled) =
        fs::discover_with_options(root, options, &should_continue, |candidate| {
            discovered += 1;
            if discovered % 100 == 0 {
                on_progress(discovered);
            }
            candidates.push(candidate);
        })?;
    result.cancelled = cancelled;
    result.failures.extend(
        failures
            .into_iter()
            .map(|(path, error)| format!("{}: {error}", path.display())),
    );
    if cancelled {
        return Ok(result);
    }
    on_progress(candidates.len());

    result.media = candidates
        .into_par_iter()
        .map(|candidate| ScannedMedia {
            id: candidate.file_id,
            root_path: candidate.root_path,
            filename: candidate
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            mime_type: photoagent_metadata::mime_for_path(&candidate.path),
            path: candidate.path,
            size_bytes: candidate.size_bytes as i64,
            width: None,
            height: None,
            created_at: candidate.created_at,
            modified_at: candidate.modified_at,
        })
        .collect();
    Ok(result)
}
pub fn scan_streaming_with_options(
    root: &Path,
    options: &fs::DiscoveryOptions,
    batch_size: usize,
    should_continue: impl Fn() -> bool,
    mut on_progress: impl FnMut(usize),
    mut on_batch: impl FnMut(Vec<ScannedMedia>),
) -> Result<(Vec<String>, bool, usize), fs::FsError> {
    let cap = batch_size.max(64);
    let mut buf = Vec::with_capacity(cap);
    let mut discovered = 0usize;
    let map_batch = |items: Vec<fs::Candidate>| -> Vec<ScannedMedia> {
        items
            .into_par_iter()
            .map(|candidate| ScannedMedia {
                id: candidate.file_id,
                root_path: candidate.root_path,
                filename: candidate
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                mime_type: photoagent_metadata::mime_for_path(&candidate.path),
                path: candidate.path,
                size_bytes: candidate.size_bytes as i64,
                width: None,
                height: None,
                created_at: candidate.created_at,
                modified_at: candidate.modified_at,
            })
            .collect()
    };

    let (raw_failures, cancelled) =
        fs::discover_with_options(root, options, &should_continue, |candidate| {
            discovered += 1;
            if discovered % 100 == 0 {
                on_progress(discovered);
            }
            buf.push(candidate);
            if buf.len() >= cap {
                let chunk = std::mem::replace(&mut buf, Vec::with_capacity(cap));
                on_batch(map_batch(chunk));
            }
        })?;

    if !cancelled && !buf.is_empty() {
        on_batch(map_batch(buf));
    }
    on_progress(discovered);
    let failures = raw_failures
        .into_iter()
        .map(|(path, error)| format!("{}: {error}", path.display()))
        .collect();
    Ok((failures, cancelled, discovered))
}

pub fn scan_read_only(root: &Path) -> Result<ScanResult, fs::FsError> {
    scan_read_only_with_options(root, &fs::DiscoveryOptions::default(), || true, |_| {})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexes_generated_sample_without_writing_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.png");
        image::RgbImage::new(20, 10).save(&path).unwrap();
        let before = std::fs::metadata(&path).unwrap().len();
        let result = scan_read_only(dir.path()).unwrap();
        assert_eq!(result.media.len(), 1);
        assert_eq!(result.media[0].mime_type, "image/png");
        assert_eq!(result.media[0].size_bytes, before as i64);
        assert_eq!(std::fs::metadata(path).unwrap().len(), before);
    }
}
