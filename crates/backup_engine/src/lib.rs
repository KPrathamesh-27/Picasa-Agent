use chrono::{DateTime, Utc};
pub use photoagent_filesystem::sha256_file;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum BackupError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("Backup cancelled")]
    Cancelled,
    #[error("Destination error: {0}")]
    InvalidDestination(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportLayout {
    PreserveHierarchy,
    ByYear,
    ByAlbum,
    ByCategory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifyMode {
    Size,
    Sha256,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupSourceItem {
    pub media_id: String,
    pub root_path: PathBuf,
    pub source_path: PathBuf,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub modified_at: i64,
    pub capture_at: Option<i64>,
    pub album_name: Option<String>,
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExistingManifestEntry {
    pub dest_path: String,
    pub source_size: i64,
    pub source_mtime: i64,
    pub sha256: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanAction {
    Copy,
    SkipUnchanged,
    MissingSource,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupPlanItem {
    pub media_id: String,
    pub source_path: PathBuf,
    pub dest_path: PathBuf,
    pub size_bytes: u64,
    pub modified_at: i64,
    pub action: PlanAction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupPlanSummary {
    pub total_items: usize,
    pub to_copy: usize,
    pub skipped_unchanged: usize,
    pub missing_source: usize,
    pub bytes_to_copy: u64,
    pub items: Vec<BackupPlanItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupProgress {
    pub job_id: String,
    pub completed_files: usize,
    pub total_files: usize,
    pub copied_bytes: u64,
    pub total_bytes: u64,
    pub failed_files: usize,
    pub mb_per_sec: f64,
    pub eta_seconds: u64,
    pub current_file: String,
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupItemOutcome {
    pub media_id: String,
    pub dest_path: String,
    pub source_size: i64,
    pub source_mtime: i64,
    pub sha256: Option<String>,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupRunResult {
    pub job_id: String,
    pub copied: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub bytes_copied: u64,
    pub elapsed_ms: u64,
    pub mb_per_sec: f64,
    pub outcomes: Vec<BackupItemOutcome>,
}

pub struct BackupControl {
    pub paused: AtomicBool,
    pub cancelled: AtomicBool,
}

impl Default for BackupControl {
    fn default() -> Self {
        Self {
            paused: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
        }
    }
}

fn sanitize_component(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Uncategorised".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn year_folder(capture_at: Option<i64>, modified_at: i64) -> String {
    let ts = capture_at.unwrap_or(modified_at);
    if ts <= 0 {
        return "Unknown Year".to_owned();
    }
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y").to_string())
        .unwrap_or_else(|| "Unknown Year".to_owned())
}

fn compute_relative_dest(item: &BackupSourceItem, layout: ExportLayout) -> PathBuf {
    match layout {
        ExportLayout::PreserveHierarchy => {
            let src_str = item.source_path.to_string_lossy();
            let root_str = item.root_path.to_string_lossy();
            let clean_src = src_str.strip_prefix(r"\\?\").unwrap_or(&src_str);
            let clean_root = root_str.strip_prefix(r"\\?\").unwrap_or(&root_str);
            let root_name = Path::new(clean_root)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Root");
            if let Ok(rel) = Path::new(clean_src).strip_prefix(Path::new(clean_root)) {
                PathBuf::from(sanitize_component(root_name)).join(rel)
            } else {
                PathBuf::from(sanitize_component(root_name)).join(&item.filename)
            }
        }
        ExportLayout::ByYear => {
            let year = year_folder(item.capture_at, item.modified_at);
            PathBuf::from(year).join(&item.filename)
        }
        ExportLayout::ByAlbum => {
            let album = sanitize_component(item.album_name.as_deref().unwrap_or("Library"));
            let year = year_folder(item.capture_at, item.modified_at);
            PathBuf::from("Albums")
                .join(album)
                .join(year)
                .join(&item.filename)
        }
        ExportLayout::ByCategory => {
            let cat = item.category.as_deref().unwrap_or_else(|| {
                if item.mime_type.starts_with("video/") {
                    "Videos"
                } else {
                    "Photos"
                }
            });
            PathBuf::from(sanitize_component(cat)).join(&item.filename)
        }
    }
}

fn deduplicate_path(candidate: PathBuf, used: &mut HashSet<PathBuf>) -> PathBuf {
    if used.insert(candidate.clone()) {
        return candidate;
    }
    let parent = candidate
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let stem = candidate
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = candidate.extension().and_then(|e| e.to_str());
    let mut counter = 1usize;
    loop {
        let name = match ext {
            Some(e) => format!("{stem} ({counter}).{e}"),
            None => format!("{stem} ({counter})"),
        };
        let next = parent.join(name);
        if used.insert(next.clone()) {
            return next;
        }
        counter += 1;
    }
}

pub fn build_plan(
    items: &[BackupSourceItem],
    dest_root: &Path,
    layout: ExportLayout,
    manifest: &std::collections::HashMap<String, ExistingManifestEntry>,
) -> BackupPlanSummary {
    let mut used_paths = HashSet::new();
    let mut plan_items = Vec::with_capacity(items.len());
    let mut to_copy = 0usize;
    let mut skipped_unchanged = 0usize;
    let mut missing_source = 0usize;
    let mut bytes_to_copy = 0u64;

    for item in items {
        let rel = compute_relative_dest(item, layout);
        let target = deduplicate_path(dest_root.join(rel), &mut used_paths);

        if !item.source_path.exists() {
            missing_source += 1;
            plan_items.push(BackupPlanItem {
                media_id: item.media_id.clone(),
                source_path: item.source_path.clone(),
                dest_path: target,
                size_bytes: item.size_bytes,
                modified_at: item.modified_at,
                action: PlanAction::MissingSource,
            });
            continue;
        }

        let target_str = target.to_string_lossy();
        let unchanged_in_manifest = manifest
            .get(&item.media_id)
            .map(|m| {
                m.status == "completed"
                    && m.dest_path == target_str.as_ref()
                    && m.source_size == item.size_bytes as i64
                    && m.source_mtime == item.modified_at
                    && target.exists()
                    && fs::metadata(&target).map(|md| md.len()).unwrap_or(0) == item.size_bytes
            })
            .unwrap_or(false);

        if unchanged_in_manifest {
            skipped_unchanged += 1;
            plan_items.push(BackupPlanItem {
                media_id: item.media_id.clone(),
                source_path: item.source_path.clone(),
                dest_path: target,
                size_bytes: item.size_bytes,
                modified_at: item.modified_at,
                action: PlanAction::SkipUnchanged,
            });
        } else {
            to_copy += 1;
            bytes_to_copy = bytes_to_copy.saturating_add(item.size_bytes);
            plan_items.push(BackupPlanItem {
                media_id: item.media_id.clone(),
                source_path: item.source_path.clone(),
                dest_path: target,
                size_bytes: item.size_bytes,
                modified_at: item.modified_at,
                action: PlanAction::Copy,
            });
        }
    }

    BackupPlanSummary {
        total_items: plan_items.len(),
        to_copy,
        skipped_unchanged,
        missing_source,
        bytes_to_copy,
        items: plan_items,
    }
}

fn copy_and_verify(
    item: &BackupPlanItem,
    verify: VerifyMode,
) -> Result<Option<String>, BackupError> {
    photoagent_filesystem::copy_file_verified(
        &item.source_path,
        &item.dest_path,
        matches!(verify, VerifyMode::Sha256),
        true,
        true,
    )
    .map_err(BackupError::Io)
}

pub fn execute_plan(
    job_id: &str,
    plan: &BackupPlanSummary,
    dest_root: &Path,
    verify: VerifyMode,
    control: &Arc<BackupControl>,
    on_progress: impl Fn(BackupProgress) + Send + Sync,
) -> BackupRunResult {
    let start = Instant::now();
    let copy_items: Vec<&BackupPlanItem> = plan
        .items
        .iter()
        .filter(|i| i.action == PlanAction::Copy)
        .collect();
    let total_files = copy_items.len();
    let total_bytes = plan.bytes_to_copy;

    let src_hdd = copy_items
        .first()
        .map(|i| photoagent_filesystem::drive_is_hdd(&i.source_path))
        .unwrap_or(false);
    let dst_hdd = photoagent_filesystem::drive_is_hdd(dest_root);
    let cpu_count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let workers = if src_hdd || dst_hdd {
        2usize.min(total_files).max(1)
    } else {
        ((cpu_count * 75) / 100).min(total_files).max(1)
    };

    let next_idx = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let bytes_done = AtomicU64::new(0);
    let outcomes = Mutex::new(Vec::with_capacity(plan.items.len()));

    // Record skipped & missing items in outcomes upfront
    {
        let mut out = outcomes.lock().unwrap();
        for item in &plan.items {
            match item.action {
                PlanAction::SkipUnchanged => out.push(BackupItemOutcome {
                    media_id: item.media_id.clone(),
                    dest_path: item.dest_path.to_string_lossy().into_owned(),
                    source_size: item.size_bytes as i64,
                    source_mtime: item.modified_at,
                    sha256: None,
                    status: "completed".to_owned(),
                    error: None,
                }),
                PlanAction::MissingSource => out.push(BackupItemOutcome {
                    media_id: item.media_id.clone(),
                    dest_path: item.dest_path.to_string_lossy().into_owned(),
                    source_size: item.size_bytes as i64,
                    source_mtime: item.modified_at,
                    sha256: None,
                    status: "missing_source".to_owned(),
                    error: Some("Source file missing".to_owned()),
                }),
                PlanAction::Copy => {}
            }
        }
    }

    if total_files > 0 {
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    while control.paused.load(Ordering::Relaxed) {
                        if control.cancelled.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(150));
                    }
                    if control.cancelled.load(Ordering::Relaxed) {
                        return;
                    }
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    if idx >= copy_items.len() {
                        return;
                    }
                    let item = copy_items[idx];
                    let outcome = match copy_and_verify(item, verify) {
                        Ok(hash) => {
                            bytes_done.fetch_add(item.size_bytes, Ordering::Relaxed);
                            BackupItemOutcome {
                                media_id: item.media_id.clone(),
                                dest_path: item.dest_path.to_string_lossy().into_owned(),
                                source_size: item.size_bytes as i64,
                                source_mtime: item.modified_at,
                                sha256: hash,
                                status: "completed".to_owned(),
                                error: None,
                            }
                        }
                        Err(err) => {
                            failed.fetch_add(1, Ordering::Relaxed);
                            BackupItemOutcome {
                                media_id: item.media_id.clone(),
                                dest_path: item.dest_path.to_string_lossy().into_owned(),
                                source_size: item.size_bytes as i64,
                                source_mtime: item.modified_at,
                                sha256: None,
                                status: "failed".to_owned(),
                                error: Some(err.to_string()),
                            }
                        }
                    };
                    outcomes.lock().unwrap().push(outcome);
                    let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
                    let copied = bytes_done.load(Ordering::Relaxed);
                    let elapsed = start.elapsed().as_secs_f64();
                    let mb_per_sec = if elapsed > 0.0 {
                        (copied as f64 / (1024.0 * 1024.0)) / elapsed
                    } else {
                        0.0
                    };
                    let remaining_bytes = total_bytes.saturating_sub(copied);
                    let eta_seconds = if mb_per_sec > 0.01 {
                        ((remaining_bytes as f64 / (1024.0 * 1024.0)) / mb_per_sec) as u64
                    } else {
                        0
                    };
                    on_progress(BackupProgress {
                        job_id: job_id.to_owned(),
                        completed_files: done,
                        total_files,
                        copied_bytes: copied,
                        total_bytes,
                        failed_files: failed.load(Ordering::Relaxed),
                        mb_per_sec,
                        eta_seconds,
                        current_file: item
                            .source_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_owned(),
                        paused: control.paused.load(Ordering::Relaxed),
                    });
                });
            }
        });
    }

    let elapsed = start.elapsed();
    let total_copied_bytes = bytes_done.load(Ordering::Relaxed);
    let secs = elapsed.as_secs_f64();
    let mb_per_sec = if secs > 0.0 {
        (total_copied_bytes as f64 / (1024.0 * 1024.0)) / secs
    } else {
        0.0
    };
    let final_outcomes = outcomes.into_inner().unwrap();
    let failed_count = failed.load(Ordering::Relaxed);
    let copied_count = completed
        .load(Ordering::Relaxed)
        .saturating_sub(failed_count);

    BackupRunResult {
        job_id: job_id.to_owned(),
        copied: copied_count,
        skipped: plan.skipped_unchanged,
        failed: failed_count,
        cancelled: control.cancelled.load(Ordering::Relaxed),
        bytes_copied: total_copied_bytes,
        elapsed_ms: elapsed.as_millis() as u64,
        mb_per_sec,
        outcomes: final_outcomes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn incremental_backup_copies_verifies_sha256_and_skips_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let src_root = dir.path().join("src");
        let dst_root = dir.path().join("dst");
        fs::create_dir_all(&src_root).unwrap();
        let f1 = src_root.join("a.jpg");
        let f2 = src_root.join("sub/b.jpg");
        fs::create_dir_all(f2.parent().unwrap()).unwrap();
        fs::write(&f1, b"photo-one-bytes").unwrap();
        fs::write(&f2, b"photo-two-bytes").unwrap();

        let items = vec![
            BackupSourceItem {
                media_id: "1".into(),
                root_path: src_root.clone(),
                source_path: f1.clone(),
                filename: "a.jpg".into(),
                mime_type: "image/jpeg".into(),
                size_bytes: 15,
                modified_at: 1_700_000_000,
                capture_at: Some(1_700_000_000),
                album_name: Some("Family Memories".into()),
                category: None,
            },
            BackupSourceItem {
                media_id: "2".into(),
                root_path: src_root.clone(),
                source_path: f2.clone(),
                filename: "b.jpg".into(),
                mime_type: "image/jpeg".into(),
                size_bytes: 15,
                modified_at: 1_700_000_000,
                capture_at: Some(1_700_000_000),
                album_name: Some("Family Memories".into()),
                category: None,
            },
        ];

        let plan1 = build_plan(&items, &dst_root, ExportLayout::ByAlbum, &HashMap::new());
        assert_eq!(plan1.to_copy, 2);
        assert_eq!(plan1.skipped_unchanged, 0);

        let control = Arc::new(BackupControl::default());
        let res1 = execute_plan(
            "job1",
            &plan1,
            &dst_root,
            VerifyMode::Sha256,
            &control,
            |_| {},
        );
        assert_eq!(res1.copied, 2);
        assert_eq!(res1.failed, 0);
        assert!(dst_root.join("Albums/Family Memories/2023/a.jpg").exists());

        let mut manifest = HashMap::new();
        for o in res1.outcomes {
            manifest.insert(
                o.media_id,
                ExistingManifestEntry {
                    dest_path: o.dest_path,
                    source_size: o.source_size,
                    source_mtime: o.source_mtime,
                    sha256: o.sha256,
                    status: o.status,
                },
            );
        }

        let plan2 = build_plan(&items, &dst_root, ExportLayout::ByAlbum, &manifest);
        assert_eq!(plan2.to_copy, 0);
        assert_eq!(plan2.skipped_unchanged, 2);
    }

    #[test]
    fn handles_filename_collisions_deterministically() {
        let dir = tempfile::tempdir().unwrap();
        let src1 = dir.path().join("r1/img.jpg");
        let src2 = dir.path().join("r2/img.jpg");
        fs::create_dir_all(src1.parent().unwrap()).unwrap();
        fs::create_dir_all(src2.parent().unwrap()).unwrap();
        fs::write(&src1, b"1").unwrap();
        fs::write(&src2, b"2").unwrap();

        let items = vec![
            BackupSourceItem {
                media_id: "1".into(),
                root_path: dir.path().join("r1"),
                source_path: src1,
                filename: "img.jpg".into(),
                mime_type: "image/jpeg".into(),
                size_bytes: 1,
                modified_at: 100,
                capture_at: Some(1_700_000_000),
                album_name: None,
                category: None,
            },
            BackupSourceItem {
                media_id: "2".into(),
                root_path: dir.path().join("r2"),
                source_path: src2,
                filename: "img.jpg".into(),
                mime_type: "image/jpeg".into(),
                size_bytes: 1,
                modified_at: 100,
                capture_at: Some(1_700_000_000),
                album_name: None,
                category: None,
            },
        ];
        let plan = build_plan(
            &items,
            &dir.path().join("out"),
            ExportLayout::ByYear,
            &HashMap::new(),
        );
        assert_ne!(plan.items[0].dest_path, plan.items[1].dest_path);
        assert!(plan.items[1]
            .dest_path
            .to_string_lossy()
            .contains("img (1).jpg"));
    }
}
