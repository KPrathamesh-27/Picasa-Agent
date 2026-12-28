use crate::{
    copy_file_verified, discover_with_options, sha256_file, Candidate, DiscoveryOptions, FsError,
};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize)]
pub struct ImportEntry {
    pub source_path: String,
    pub dest_path: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub batch_id: String,
    pub imported_count: usize,
    pub skipped_duplicates: usize,
    pub failed_count: usize,
    pub cancelled: bool,
    pub entries: Vec<ImportEntry>,
}

fn year_month_from_time(t: Option<SystemTime>) -> (String, String) {
    let secs = t
        .and_then(|st| st.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if secs <= 0 {
        return ("Unsorted".to_owned(), "Unknown".to_owned());
    }
    let z = secs.div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (format!("{year:04}"), format!("{year:04}-{m:02}"))
}

fn collision_safe_dest(dir: &Path, filename: &str) -> PathBuf {
    let p = dir.join(filename);
    if !p.exists() {
        return p;
    }
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = Path::new(filename).extension().and_then(|e| e.to_str());
    let mut n = 1usize;
    loop {
        let name = match ext {
            Some(e) if !e.is_empty() => format!("{stem}_{n}.{e}"),
            _ => format!("{stem}_{n}"),
        };
        let cand = dir.join(name);
        if !cand.exists() {
            return cand;
        }
        n += 1;
    }
}

/// Import media from a local folder or removable drive into `dest_dir/YYYY/YYYY-MM/`
/// using SHA-256 duplicate skipping and verified atomic copy. Never modifies or deletes source files.
pub fn import_from_folder(
    source_dir: &Path,
    dest_dir: &Path,
    existing_hashes: &HashSet<String>,
    should_continue: impl Fn() -> bool,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<ImportReport, FsError> {
    if !source_dir.is_dir() {
        return Err(FsError::NotDirectory(source_dir.to_path_buf()));
    }
    std::fs::create_dir_all(dest_dir)?;

    let mut candidates: Vec<Candidate> = Vec::new();
    let (_, cancelled) = discover_with_options(
        source_dir,
        &DiscoveryOptions::default(),
        &should_continue,
        |c| {
            candidates.push(c);
        },
    )?;
    let batch_id = uuid::Uuid::new_v4().to_string();
    if cancelled {
        return Ok(ImportReport {
            batch_id,
            imported_count: 0,
            skipped_duplicates: 0,
            failed_count: 0,
            cancelled: true,
            entries: Vec::new(),
        });
    }

    let total = candidates.len();
    let mut seen_hashes = existing_hashes.clone();
    // Seed hashes of files already present in dest_dir for crash/interruption idempotency
    let mut existing_dest = Vec::new();
    let _ = discover_with_options(
        dest_dir,
        &DiscoveryOptions::default(),
        &should_continue,
        |c| {
            existing_dest.push(c);
        },
    );
    for d in existing_dest {
        if let Ok(h) = sha256_file(&d.path) {
            seen_hashes.insert(h);
        }
    }
    let mut entries = Vec::new();
    let mut skipped_duplicates = 0usize;
    let mut failed_count = 0usize;

    for (idx, c) in candidates.iter().enumerate() {
        if !should_continue() {
            return Ok(ImportReport {
                batch_id,
                imported_count: entries.len(),
                skipped_duplicates,
                failed_count,
                cancelled: true,
                entries,
            });
        }
        let Ok(hash) = sha256_file(&c.path) else {
            failed_count += 1;
            continue;
        };
        if !seen_hashes.insert(hash.clone()) {
            skipped_duplicates += 1;
            on_progress(idx + 1, total);
            continue;
        }
        let (year, ym) = year_month_from_time(c.modified_at.or(c.created_at));
        let target_dir = dest_dir.join(year).join(ym);
        if std::fs::create_dir_all(&target_dir).is_err() {
            failed_count += 1;
            continue;
        }
        let fname = c
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("imported_media");
        let dest_path = collision_safe_dest(&target_dir, fname);
        match copy_file_verified(&c.path, &dest_path, true, true, false) {
            Ok(_) => {
                entries.push(ImportEntry {
                    source_path: c.path.to_string_lossy().into_owned(),
                    dest_path: dest_path.to_string_lossy().into_owned(),
                    sha256: hash,
                    size_bytes: c.size_bytes,
                });
            }
            Err(_) => {
                failed_count += 1;
            }
        }
        on_progress(idx + 1, total);
    }

    Ok(ImportReport {
        batch_id,
        imported_count: entries.len(),
        skipped_duplicates,
        failed_count,
        cancelled: false,
        entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_with_duplicate_skip_collision_safety_and_source_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("sd_card");
        let dst = dir.path().join("library");
        std::fs::create_dir_all(&src).unwrap();

        let p1 = src.join("a.jpg");
        let p2 = src.join("a_dup.jpg");
        let p3 = src.join("b.jpg");
        std::fs::write(&p1, b"photo-one-bytes").unwrap();
        std::fs::write(&p2, b"photo-one-bytes").unwrap();
        std::fs::write(&p3, b"photo-two-bytes").unwrap();

        let existing = HashSet::new();
        let rep = import_from_folder(&src, &dst, &existing, || true, |_, _| {}).unwrap();
        assert!(!rep.cancelled);
        assert_eq!(rep.imported_count, 2);
        assert_eq!(rep.skipped_duplicates, 1);
        assert_eq!(rep.failed_count, 0);
        // Source files untouched
        assert!(p1.exists() && p2.exists() && p3.exists());
    }
}
