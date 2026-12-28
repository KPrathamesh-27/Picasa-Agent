pub mod designer;
pub mod executor;
pub mod strategy;
pub use designer::*;
pub use executor::*;
pub use strategy::*;

use chrono::{DateTime, Datelike};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Default)]
pub struct OrganiseInput {
    pub media_id: String,
    pub root_id: String,
    pub root_path: PathBuf,
    pub source_path: PathBuf,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub category: Option<String>,
    pub confidence: Option<f32>,
    pub tags: Vec<String>,
    pub person_names: Vec<String>,
    pub face_cluster_ids: Vec<String>,
    pub capture_at: Option<i64>,
    pub modified_at: Option<i64>,
    pub gps_lat: Option<f64>,
    pub gps_lon: Option<f64>,
    pub ocr_text: Option<String>,
    pub duplicate_group_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposedMove {
    pub media_id: String,
    pub root_id: String,
    pub source_path: String,
    pub proposed_dest: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrganisePlanSummary {
    pub scanned: usize,
    pub preserved_custom_folders: usize,
    pub proposed_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExecuteMovesResult {
    pub batch_id: String,
    pub moved: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}

const GENERIC_FOLDER_NAMES: &[&str] = &[
    "new folder",
    "dcim",
    "camera",
    "downloads",
    "whatsapp images",
    "whatsapp video",
    "pictures",
    "photos",
    "images",
    "100andro",
    "100apple",
];

fn is_generic_folder(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    GENERIC_FOLDER_NAMES.contains(&lower.as_str()) || lower.starts_with("new folder")
}

pub fn year_folder(ts: Option<i64>) -> String {
    ts.and_then(|s| DateTime::from_timestamp(s, 0))
        .map(|dt| dt.year().to_string())
        .unwrap_or_else(|| "Undated".to_owned())
}

fn year_month_folder(ts: Option<i64>) -> String {
    ts.and_then(|s| DateTime::from_timestamp(s, 0))
        .map(|dt| format!("{:04}-{:02}", dt.year(), dt.month()))
        .unwrap_or_else(|| "Undated".to_owned())
}

fn sanitize_segment(s: &str) -> String {
    designer::sanitize_folder_segment(s)
}

fn dedupe_dest(dest: PathBuf, used: &mut HashSet<PathBuf>) -> PathBuf {
    if !used.contains(&dest) && !dest.exists() {
        used.insert(dest.clone());
        return dest;
    }
    let stem = dest
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_owned();
    let ext = dest
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let parent = dest.parent().unwrap_or_else(|| Path::new(""));
    for i in 1..10_000 {
        let cand = parent.join(format!("{stem} ({i}){ext}"));
        if !used.contains(&cand) && !cand.exists() {
            used.insert(cand.clone());
            return cand;
        }
    }
    dest
}

/// Discovers existing folder structure and proposes moves ONLY for files in root or generic dump folders.
/// Files already inside meaningful custom folders (e.g., "Goa Trip", "Amruta Didi birthday") are preserved.
pub fn build_organise_plan(inputs: &[OrganiseInput]) -> (OrganisePlanSummary, Vec<ProposedMove>) {
    let mut preserved = 0usize;
    let mut used_dests = HashSet::new();
    let mut moves = Vec::new();

    for item in inputs {
        let parent = item.source_path.parent();
        let in_root = parent.map(|p| p == item.root_path).unwrap_or(true);
        let parent_name = parent
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("");

        if !in_root && !is_generic_folder(parent_name) {
            preserved += 1;
            continue;
        }

        let year = year_folder(item.capture_at.or(item.modified_at));
        let ym = year_month_folder(item.capture_at.or(item.modified_at));
        let cat_raw = item.category.as_deref().unwrap_or("Other");

        let (bucket_dir, primary_label): (PathBuf, String) = if item.mime_type.starts_with("video/")
        {
            (
                item.root_path.join("Videos").join(&year),
                "Video".to_owned(),
            )
        } else {
            match cat_raw {
                "Receipts" | "Documents" => (
                    item.root_path.join("Documents & Receipts").join(&year),
                    cat_raw.to_owned(),
                ),
                "Screenshots" => (
                    item.root_path.join("Screenshots").join(&year),
                    "Screenshots".to_owned(),
                ),
                _ if !item.person_names.is_empty() => {
                    let who = if item.person_names.len() == 1 {
                        sanitize_segment(&item.person_names[0])
                    } else {
                        "Group & Family".to_owned()
                    };
                    (
                        item.root_path.join("People").join(&who).join(&ym),
                        format!("People: {who}"),
                    )
                }
                "Celebrations" | "Family" => (
                    item.root_path.join("Celebrations & Events").join(&ym),
                    cat_raw.to_owned(),
                ),
                "Travel" | "Architecture" => (
                    item.root_path.join("Travel & Places").join(&ym),
                    cat_raw.to_owned(),
                ),
                "Nature" | "Pets" => (
                    item.root_path.join("Nature & Outdoors").join(&ym),
                    cat_raw.to_owned(),
                ),
                "Food" => (
                    item.root_path.join("Food & Dining").join(&ym),
                    "Food".to_owned(),
                ),
                "Art" => (
                    item.root_path.join("Art & Posters").join(&ym),
                    "Art".to_owned(),
                ),
                _ => (
                    item.root_path.join("Personal").join(&ym),
                    if cat_raw == "Other" {
                        "Personal".to_owned()
                    } else {
                        cat_raw.to_owned()
                    },
                ),
            }
        };

        let raw_dest = bucket_dir.join(&item.filename);
        if raw_dest == item.source_path {
            preserved += 1;
            continue;
        }
        let final_dest = dedupe_dest(raw_dest, &mut used_dests);
        let tag_list = if item.tags.is_empty() {
            primary_label
        } else {
            item.tags.join(", ")
        };
        let reason = format!("AI: {tag_list}");
        moves.push(ProposedMove {
            media_id: item.media_id.clone(),
            root_id: item.root_id.clone(),
            source_path: item.source_path.to_string_lossy().into_owned(),
            proposed_dest: final_dest.to_string_lossy().into_owned(),
            reason,
        });
    }

    (
        OrganisePlanSummary {
            scanned: inputs.len(),
            preserved_custom_folders: preserved,
            proposed_count: moves.len(),
        },
        moves,
    )
}

/// Executes approved file moves safely (never overwrites existing destination; cross-drive fallback).
/// Returns `(succeeded_tuples, errors)` where each tuple is `(id, old_path, new_path)`.
pub fn execute_file_moves(
    items: &[(String, PathBuf, PathBuf)],
) -> (Vec<(String, String, String)>, Vec<String>) {
    let mut succeeded = Vec::new();
    let mut errors = Vec::new();

    for (id, src, dst) in items {
        if src == dst {
            continue;
        }
        if !src.exists() {
            errors.push(format!("Missing source: {}", src.display()));
            continue;
        }
        if dst.exists() {
            errors.push(format!("Destination already exists: {}", dst.display()));
            continue;
        }
        if let Some(parent) = dst.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                errors.push(format!("Cannot create {}: {e}", parent.display()));
                continue;
            }
        }
        match std::fs::rename(src, dst) {
            Ok(()) => {
                succeeded.push((
                    id.clone(),
                    src.to_string_lossy().into_owned(),
                    dst.to_string_lossy().into_owned(),
                ));
            }
            Err(_) => {
                // Cross-volume fallback: atomic .photoagent-tmp copy -> SHA-256 verify -> preserve times -> remove source
                match photoagent_filesystem::copy_file_verified(src, dst, true, true, false) {
                    Ok(_) => {
                        if let Err(e) = std::fs::remove_file(src) {
                            let _ = std::fs::remove_file(dst);
                            errors
                                .push(format!("Could not remove original {}: {e}", src.display()));
                        } else {
                            succeeded.push((
                                id.clone(),
                                src.to_string_lossy().into_owned(),
                                dst.to_string_lossy().into_owned(),
                            ));
                        }
                    }
                    Err(e) => {
                        errors.push(format!("Move failed for {}: {e}", src.display()));
                    }
                }
            }
        }
    }
    (succeeded, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_custom_folders_and_proposes_for_generic_ones() {
        let root = PathBuf::from("D:/Pictures");
        let inputs = vec![
            OrganiseInput {
                media_id: "1".into(),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join("Goa Trip/beach.jpg"),
                filename: "beach.jpg".into(),
                mime_type: "image/jpeg".into(),
                category: Some("Travel".into()),
                tags: vec!["Travel".into()],
                person_names: Vec::new(),
                capture_at: Some(1_700_000_000),
                modified_at: None,
                ..Default::default()
            },
            OrganiseInput {
                media_id: "2".into(),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join("New folder/receipt.png"),
                filename: "receipt.png".into(),
                mime_type: "image/png".into(),
                category: Some("Receipts".into()),
                tags: vec!["Receipts".into()],
                person_names: Vec::new(),
                capture_at: Some(1_700_000_000),
                modified_at: None,
                ..Default::default()
            },
        ];
        let (summary, moves) = build_organise_plan(&inputs);
        assert_eq!(summary.preserved_custom_folders, 1);
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].media_id, "2");
        assert!(moves[0]
            .proposed_dest
            .replace('\\', "/")
            .ends_with("Documents & Receipts/2023/receipt.png"));
    }

    #[test]
    fn executes_move_and_rolls_back_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.jpg");
        let dst = tmp.path().join("2025/a.jpg");
        std::fs::write(&src, b"photo-bytes").unwrap();

        let (ok, errs) = execute_file_moves(&[("m1".into(), src.clone(), dst.clone())]);
        assert!(errs.is_empty());
        assert_eq!(ok.len(), 1);
        assert!(!src.exists());
        assert!(dst.exists());

        // Rollback reverses (dst -> src)
        let (rb_ok, rb_errs) = execute_file_moves(&[("m1".into(), dst.clone(), src.clone())]);
        assert!(rb_errs.is_empty());
        assert_eq!(rb_ok.len(), 1);
        assert!(src.exists());
        assert!(!dst.exists());
    }
}
