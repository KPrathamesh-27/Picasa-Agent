use crate::{
    sanitize_folder_segment, ConfidenceBand, OrganiseConfig, OrganiseInput, ProposedFolderTree,
};
use photoagent_filesystem::{
    available_disk_bytes, destination_exists_ci, is_reparse_point_or_symlink, sha256_file,
    stage_copy_verified, validate_move_paths,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedFileMove {
    pub media_id: String,
    pub root_id: String,
    pub source_path: String,
    pub dest_path: String,
    pub size_bytes: u64,
    pub expected_sha256: Option<String>,
    pub confidence_band: ConfidenceBand,
    pub reason: String,
    pub collision_resolved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImmutableOrganisationPlan {
    pub plan_id: String,
    pub root_id: String,
    pub root_path: String,
    pub plan_hash: String,
    pub moves: Vec<PlannedFileMove>,
    pub new_folders: Vec<String>,
    pub retained_folders: Vec<String>,
    pub removable_empty_folders: Vec<String>,
    pub unmovable_files: Vec<(String, String)>,
    pub uncertain_count: usize,
    pub collision_count: usize,
    pub estimated_bytes: u64,
    pub estimated_duration_ms: u64,
}

fn node_rel_segments(
    node_id: &str,
    by_id: &HashMap<&str, &crate::ProposedFolderNode>,
) -> Vec<String> {
    let mut segs = Vec::new();
    let mut cur = Some(node_id);
    let mut seen = HashSet::new();
    while let Some(id) = cur {
        if !seen.insert(id) {
            break;
        }
        let Some(node) = by_id.get(id) else {
            break;
        };
        segs.push(sanitize_folder_segment(&node.name));
        cur = node.parent_id.as_deref();
    }
    segs.reverse();
    segs
}

/// Builds an immutable Stage D organisation plan & preview from a `ProposedFolderTree` without mutating disk.
pub fn build_immutable_plan(
    tree: &ProposedFolderTree,
    inputs: &[OrganiseInput],
    root_path: &Path,
    config: &OrganiseConfig,
) -> ImmutableOrganisationPlan {
    let by_id: HashMap<&str, &crate::ProposedFolderNode> =
        tree.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let input_by_id: HashMap<&str, &OrganiseInput> =
        inputs.iter().map(|i| (i.media_id.as_str(), i)).collect();

    let mut used_lower = HashSet::new();
    let mut seeded_dirs: HashSet<PathBuf> = HashSet::new();
    let mut dir_valid_cache: HashMap<(PathBuf, PathBuf), Result<(), String>> = HashMap::new();
    let norm_root_lower = root_path
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .unwrap_or(&root_path.to_string_lossy())
        .to_lowercase();
    let mut moves = Vec::new();
    let mut new_folders_set: HashSet<String> = HashSet::new();
    let mut retained_folders_set: HashSet<String> = HashSet::new();
    let mut unmovable_files = Vec::new();
    let mut uncertain_count = 0usize;
    let mut collision_count = 0usize;
    let mut estimated_bytes = 0u64;

    for node in &tree.nodes {
        if node.file_ids.is_empty() {
            continue;
        }
        let rel_segs = node_rel_segments(&node.id, &by_id);
        let mut dest_dir = root_path.to_path_buf();
        for seg in &rel_segs {
            dest_dir = dest_dir.join(seg);
        }
        let dest_dir_exists = dest_dir.exists();
        if !dest_dir_exists {
            new_folders_set.insert(dest_dir.to_string_lossy().into_owned());
        } else {
            retained_folders_set.insert(dest_dir.to_string_lossy().into_owned());
            if seeded_dirs.insert(dest_dir.clone()) {
                if let Ok(rd) = fs::read_dir(&dest_dir) {
                    for entry in rd.flatten() {
                        used_lower.insert(entry.path().to_string_lossy().to_ascii_lowercase());
                    }
                }
            }
        }

        let mut fids = node.file_ids.clone();
        fids.sort();
        for fid in fids {
            let Some(inp) = input_by_id.get(fid.as_str()) else {
                continue;
            };
            if tree.excluded_media_ids.contains(&inp.media_id) {
                continue;
            }
            let raw_dest = dest_dir.join(&inp.filename);
            if raw_dest == inp.source_path {
                retained_folders_set.insert(dest_dir.to_string_lossy().into_owned());
                continue;
            }
            if inp.filename.contains("..") || is_reparse_point_or_symlink(&inp.source_path) {
                unmovable_files.push((
                    inp.source_path.to_string_lossy().into_owned(),
                    "Invalid or reparse source path".to_owned(),
                ));
                continue;
            }
            let src_parent = inp
                .source_path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .to_path_buf();
            let dir_check = dir_valid_cache
                .entry((src_parent, dest_dir.clone()))
                .or_insert_with(|| {
                    let norm_dst = dest_dir
                        .to_string_lossy()
                        .strip_prefix(r"\\?\")
                        .unwrap_or(&dest_dir.to_string_lossy())
                        .to_lowercase();
                    if !norm_dst.starts_with(&norm_root_lower) {
                        return Err(format!(
                            "Destination escapes library root: {}",
                            dest_dir.display()
                        ));
                    }
                    validate_move_paths(root_path, &inp.source_path, &raw_dest)
                        .map_err(|e| e.to_string())
                });
            if let Err(e) = dir_check {
                unmovable_files.push((inp.source_path.to_string_lossy().into_owned(), e.clone()));
                continue;
            }

            let raw_key = raw_dest.to_string_lossy().to_ascii_lowercase();
            let final_dest = if used_lower.insert(raw_key) {
                raw_dest.clone()
            } else {
                let stem = raw_dest
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file");
                let ext = raw_dest
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| format!(".{e}"))
                    .unwrap_or_default();
                let mut picked = raw_dest.clone();
                for i in 1..10_000 {
                    let cand = dest_dir.join(format!("{stem} ({i}){ext}"));
                    if used_lower.insert(cand.to_string_lossy().to_ascii_lowercase()) {
                        picked = cand;
                        break;
                    }
                }
                picked
            };
            let collision_resolved = final_dest != raw_dest;
            if collision_resolved {
                collision_count += 1;
            }
            let (band, _) = crate::assess_confidence(inp, config);
            if band != ConfidenceBand::High {
                uncertain_count += 1;
            }
            estimated_bytes = estimated_bytes.saturating_add(inp.size_bytes);
            moves.push(PlannedFileMove {
                media_id: inp.media_id.clone(),
                root_id: inp.root_id.clone(),
                source_path: inp.source_path.to_string_lossy().into_owned(),
                dest_path: final_dest.to_string_lossy().into_owned(),
                size_bytes: inp.size_bytes,
                expected_sha256: None,
                confidence_band: band,
                reason: node.rationale.clone(),
                collision_resolved,
            });
        }
    }

    moves.sort_by(|a, b| a.media_id.cmp(&b.media_id));
    let mut hasher = Sha256::new();
    for m in &moves {
        hasher.update(m.media_id.as_bytes());
        hasher.update(b"|");
        hasher.update(m.source_path.as_bytes());
        hasher.update(b"|");
        hasher.update(m.dest_path.as_bytes());
        hasher.update(b"\n");
    }
    let plan_hash = format!("{:x}", hasher.finalize());

    let mut new_folders: Vec<String> = new_folders_set.into_iter().collect();
    new_folders.sort();
    let mut retained_folders: Vec<String> = retained_folders_set.into_iter().collect();
    retained_folders.sort();
    // Conservative estimate: ~2ms per same-volume rename + 150 MB/s copy overhead
    let estimated_duration_ms = (moves.len() as u64) * 2 + (estimated_bytes / 150_000).max(1);

    ImmutableOrganisationPlan {
        plan_id: tree.plan_id.clone(),
        root_id: tree.root_id.clone(),
        root_path: root_path.to_string_lossy().into_owned(),
        plan_hash,
        moves,
        new_folders,
        retained_folders,
        removable_empty_folders: Vec::new(),
        unmovable_files,
        uncertain_count,
        collision_count,
        estimated_bytes,
        estimated_duration_ms,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MoveState {
    Pending,
    Started,
    DestinationStaged,
    DestinationVerified,
    FilesystemCommitted,
    DatabaseCommitted,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalMoveSpec {
    pub media_id: String,
    pub source_path: String,
    pub dest_path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JournalEntry {
    Header {
        seq: u64,
        batch_id: String,
        plan_hash: String,
        root_id: String,
        root_path: String,
        started_at: u64,
        moves: Vec<JournalMoveSpec>,
    },
    Transition {
        seq: u64,
        media_id: String,
        state: MoveState,
        tmp_path: Option<String>,
        sha256: Option<String>,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveRecoveryStatus {
    pub media_id: String,
    pub final_state: MoveState,
    pub current_path: String,
    pub sha256: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganiserJournalSummary {
    pub batch_id: String,
    pub started_at: u64,
    pub total_moves: usize,
    pub status: String,
}

pub fn list_journal_summaries(journal_dir: &Path) -> Result<Vec<OrganiserJournalSummary>, String> {
    if !journal_dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(journal_dir).map_err(|e| e.to_string())? {
        let Ok(e) = entry else { continue };
        let path = e.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.ends_with(".jsonl") {
            continue;
        }
        let status = if name.ends_with(".completed.jsonl") {
            "completed"
        } else {
            "incomplete"
        };
        if let Ok(content) = fs::read_to_string(&path) {
            if let Some(first_line) = content.lines().next() {
                if let Ok(JournalEntry::Header {
                    batch_id,
                    started_at,
                    moves,
                    ..
                }) = serde_json::from_str::<JournalEntry>(first_line)
                {
                    out.push(OrganiserJournalSummary {
                        batch_id,
                        started_at,
                        total_moves: moves.len(),
                        status: status.to_owned(),
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalExecutionResult {
    pub batch_id: String,
    pub plan_hash: String,
    pub journal_path: String,
    pub completed: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub statuses: Vec<MoveRecoveryStatus>,
    pub errors: Vec<String>,
}

struct DurableJournalWriter {
    writer: BufWriter<File>,
    seq: u64,
}

impl DurableJournalWriter {
    fn create(path: &Path, header: JournalEntry) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create_new(true).write(true).open(path)?;
        let mut this = Self {
            writer: BufWriter::new(file),
            seq: 0,
        };
        this.append_raw(&header, true)?;
        Ok(this)
    }

    fn open_append(path: &Path, next_seq: u64) -> std::io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self {
            writer: BufWriter::new(file),
            seq: next_seq,
        })
    }

    fn append_raw(&mut self, entry: &JournalEntry, sync: bool) -> std::io::Result<()> {
        let line = serde_json::to_string(entry)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        self.writer.write_all(line.as_bytes())?;
        self.writer.write_all(b"\n")?;
        self.writer.flush()?;
        if sync {
            self.writer.get_ref().sync_all()?;
        }
        self.seq += 1;
        Ok(())
    }

    fn transition(
        &mut self,
        media_id: &str,
        state: MoveState,
        tmp_path: Option<&Path>,
        sha256: Option<&str>,
        error: Option<&str>,
    ) -> std::io::Result<()> {
        let entry = JournalEntry::Transition {
            seq: self.seq,
            media_id: media_id.to_owned(),
            state,
            tmp_path: tmp_path.map(|p| p.to_string_lossy().into_owned()),
            sha256: sha256.map(str::to_owned),
            error: error.map(str::to_owned),
        };
        let sync = matches!(
            state,
            MoveState::Started
                | MoveState::DestinationVerified
                | MoveState::FilesystemCommitted
                | MoveState::DatabaseCommitted
                | MoveState::Completed
                | MoveState::Failed
        );
        self.append_raw(&entry, sync)
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Pre-flight validation for an `ImmutableOrganisationPlan` (paths, collisions, free space).
pub fn preflight_plan(plan: &ImmutableOrganisationPlan) -> Result<(), String> {
    let root = Path::new(&plan.root_path);
    if !root.is_dir() {
        return Err(format!("Library root does not exist: {}", plan.root_path));
    }
    let avail = available_disk_bytes(root).unwrap_or(u64::MAX);
    if avail < plan.estimated_bytes {
        return Err(format!(
            "Insufficient disk space: need {} bytes, {} available",
            plan.estimated_bytes, avail
        ));
    }
    let mut seen_dst = HashSet::new();
    for m in &plan.moves {
        let src = Path::new(&m.source_path);
        let dst = Path::new(&m.dest_path);
        validate_move_paths(root, src, dst).map_err(|e| e.to_string())?;
        if !seen_dst.insert(m.dest_path.to_lowercase()) {
            return Err(format!("Duplicate destination in plan: {}", m.dest_path));
        }
        if destination_exists_ci(dst).map_err(|e| e.to_string())? {
            return Err(format!("Destination already exists: {}", m.dest_path));
        }
    }
    Ok(())
}

/// Executes an `ImmutableOrganisationPlan` with a durable append-only journal and per-move
/// state machine (`PENDING -> STARTED -> DESTINATION_STAGED -> DESTINATION_VERIFIED -> FILESYSTEM_COMMITTED -> DATABASE_COMMITTED -> COMPLETED`).
/// `fault_hook` (for tests) is invoked after each state transition; returning `Err(msg)` aborts immediately to simulate a crash.
pub fn execute_plan_with_journal<F, H>(
    plan: &ImmutableOrganisationPlan,
    journal_dir: &Path,
    cancel: &AtomicBool,
    mut commit_db: F,
    mut fault_hook: Option<H>,
) -> Result<JournalExecutionResult, String>
where
    F: FnMut(&str, &str, &str, &str) -> Result<(), String>,
    H: FnMut(&str, MoveState) -> Result<(), String>,
{
    preflight_plan(plan)?;
    let batch_id = uuid::Uuid::new_v4().to_string();
    let journal_path = journal_dir.join(format!("{batch_id}.jsonl"));
    let specs: Vec<JournalMoveSpec> = plan
        .moves
        .iter()
        .map(|m| JournalMoveSpec {
            media_id: m.media_id.clone(),
            source_path: m.source_path.clone(),
            dest_path: m.dest_path.clone(),
            size_bytes: m.size_bytes,
        })
        .collect();

    let mut jw = DurableJournalWriter::create(
        &journal_path,
        JournalEntry::Header {
            seq: 0,
            batch_id: batch_id.clone(),
            plan_hash: plan.plan_hash.clone(),
            root_id: plan.root_id.clone(),
            root_path: plan.root_path.clone(),
            started_at: now_secs(),
            moves: specs,
        },
    )
    .map_err(|e| format!("Cannot create journal: {e}"))?;

    let root = Path::new(&plan.root_path);
    let mut statuses = Vec::with_capacity(plan.moves.len());
    let mut errors = Vec::new();
    let mut completed = 0usize;
    let mut failed = 0usize;
    let mut cancelled = false;

    for m in &plan.moves {
        if cancel.load(Ordering::Acquire) {
            cancelled = true;
            break;
        }
        let src = Path::new(&m.source_path);
        let dst = Path::new(&m.dest_path);

        let step_res: Result<(String, Option<String>), String> = (|| {
            jw.transition(&m.media_id, MoveState::Started, None, None, None)
                .map_err(|e| e.to_string())?;
            if let Some(ref mut h) = fault_hook {
                h(&m.media_id, MoveState::Started)?;
            }

            if !src.exists() {
                return Err(format!("Stale plan — missing source: {}", src.display()));
            }
            let src_meta = fs::metadata(src).map_err(|e| e.to_string())?;
            if m.size_bytes > 0 && src_meta.len() != m.size_bytes {
                return Err(format!(
                    "Stale plan — source size changed for {} (expected {}, got {})",
                    src.display(),
                    m.size_bytes,
                    src_meta.len()
                ));
            }
            validate_move_paths(root, src, dst).map_err(|e| e.to_string())?;
            if destination_exists_ci(dst).map_err(|e| e.to_string())? {
                return Err(format!(
                    "Destination appeared during execution: {}",
                    dst.display()
                ));
            }
            let src_hash = sha256_file(src).map_err(|e| e.to_string())?;

            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }

            // Try atomic same-volume rename first; fallback to verified staged copy.
            match fs::rename(src, dst) {
                Ok(()) => {
                    let dst_hash = sha256_file(dst).map_err(|e| e.to_string())?;
                    if dst_hash != src_hash {
                        return Err("Post-rename SHA-256 verification mismatch".into());
                    }
                    jw.transition(
                        &m.media_id,
                        MoveState::DestinationVerified,
                        None,
                        Some(&dst_hash),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    if let Some(ref mut h) = fault_hook {
                        h(&m.media_id, MoveState::DestinationVerified)?;
                    }
                    jw.transition(
                        &m.media_id,
                        MoveState::FilesystemCommitted,
                        None,
                        Some(&dst_hash),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    if let Some(ref mut h) = fault_hook {
                        h(&m.media_id, MoveState::FilesystemCommitted)?;
                    }
                    commit_db(&m.media_id, &m.source_path, &m.dest_path, &batch_id)?;
                    jw.transition(
                        &m.media_id,
                        MoveState::DatabaseCommitted,
                        None,
                        Some(&dst_hash),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    if let Some(ref mut h) = fault_hook {
                        h(&m.media_id, MoveState::DatabaseCommitted)?;
                    }
                    jw.transition(
                        &m.media_id,
                        MoveState::Completed,
                        None,
                        Some(&dst_hash),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    Ok((m.dest_path.clone(), Some(dst_hash)))
                }
                Err(_) => {
                    let (tmp_path, dst_hash) =
                        stage_copy_verified(src, dst).map_err(|e| e.to_string())?;
                    jw.transition(
                        &m.media_id,
                        MoveState::DestinationStaged,
                        Some(&tmp_path),
                        Some(&src_hash),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    if let Some(ref mut h) = fault_hook {
                        h(&m.media_id, MoveState::DestinationStaged)?;
                    }
                    jw.transition(
                        &m.media_id,
                        MoveState::DestinationVerified,
                        Some(&tmp_path),
                        Some(&dst_hash),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    if let Some(ref mut h) = fault_hook {
                        h(&m.media_id, MoveState::DestinationVerified)?;
                    }
                    fs::rename(&tmp_path, dst).map_err(|e| e.to_string())?;
                    fs::remove_file(src).map_err(|e| e.to_string())?;
                    jw.transition(
                        &m.media_id,
                        MoveState::FilesystemCommitted,
                        None,
                        Some(&dst_hash),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    if let Some(ref mut h) = fault_hook {
                        h(&m.media_id, MoveState::FilesystemCommitted)?;
                    }
                    commit_db(&m.media_id, &m.source_path, &m.dest_path, &batch_id)?;
                    jw.transition(
                        &m.media_id,
                        MoveState::DatabaseCommitted,
                        None,
                        Some(&dst_hash),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    if let Some(ref mut h) = fault_hook {
                        h(&m.media_id, MoveState::DatabaseCommitted)?;
                    }
                    jw.transition(
                        &m.media_id,
                        MoveState::Completed,
                        None,
                        Some(&dst_hash),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    Ok((m.dest_path.clone(), Some(dst_hash)))
                }
            }
        })();

        match step_res {
            Ok((cur_path, sha)) => {
                completed += 1;
                statuses.push(MoveRecoveryStatus {
                    media_id: m.media_id.clone(),
                    final_state: MoveState::Completed,
                    current_path: cur_path,
                    sha256: sha,
                    error: None,
                });
            }
            Err(err) => {
                // If fault_hook injected a crash, propagate immediately without marking Failed.
                if err.starts_with("INJECTED_CRASH:") {
                    return Err(err);
                }
                let _ = jw.transition(&m.media_id, MoveState::Failed, None, None, Some(&err));
                failed += 1;
                errors.push(err.clone());
                statuses.push(MoveRecoveryStatus {
                    media_id: m.media_id.clone(),
                    final_state: MoveState::Failed,
                    current_path: m.source_path.clone(),
                    sha256: None,
                    error: Some(err),
                });
            }
        }
    }

    Ok(JournalExecutionResult {
        batch_id,
        plan_hash: plan.plan_hash.clone(),
        journal_path: journal_path.to_string_lossy().into_owned(),
        completed,
        failed,
        cancelled,
        statuses,
        errors,
    })
}

#[derive(Debug, Clone)]
struct ParsedJournal {
    batch_id: String,
    plan_hash: String,
    moves: Vec<JournalMoveSpec>,
    latest: HashMap<String, (MoveState, Option<String>, Option<String>)>,
    next_seq: u64,
}

fn parse_journal(path: &Path) -> Result<ParsedJournal, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let reader = BufReader::new(file);
    let lines: Vec<String> = reader.lines().map_while(Result::ok).collect();
    let mut batch_id = String::new();
    let mut plan_hash = String::new();
    let mut moves = Vec::new();
    let mut latest: HashMap<String, (MoveState, Option<String>, Option<String>)> = HashMap::new();
    let mut next_seq = 0u64;

    let mut seen_seqs = HashSet::new();

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<JournalEntry>(trimmed) {
            Ok(JournalEntry::Header {
                seq,
                batch_id: bid,
                plan_hash: ph,
                moves: ms,
                ..
            }) => {
                if seq != 0 || !seen_seqs.insert(seq) {
                    return Err(format!("Invalid header sequence number {seq}"));
                }
                batch_id = bid;
                plan_hash = ph;
                moves = ms;
                next_seq = seq + 1;
            }
            Ok(JournalEntry::Transition {
                seq,
                media_id,
                state,
                tmp_path,
                sha256,
                ..
            }) => {
                if !seen_seqs.insert(seq) {
                    return Err(format!("Duplicate journal sequence number {seq}"));
                }
                if seq != next_seq {
                    return Err(format!(
                        "Out-of-order or missing journal sequence: expected {next_seq}, got {seq}"
                    ));
                }
                latest.insert(media_id, (state, tmp_path, sha256));
                next_seq = seq + 1;
            }
            Err(e) if idx + 1 == lines.len() => {
                // Incomplete/corrupted final record after mid-write crash: ignore tail record.
                let _ = e;
            }
            Err(e) => {
                return Err(format!("Corrupted journal line {}: {e}", idx + 1));
            }
        }
    }

    if batch_id.is_empty() {
        return Err("Journal missing header".into());
    }
    Ok(ParsedJournal {
        batch_id,
        plan_hash,
        moves,
        latest,
        next_seq,
    })
}

/// Reconciles an interrupted journal idempotently, per-move, updating SQLite for any
/// `FilesystemCommitted` moves and completing or cleaning up staged temp files.
pub fn recover_journal<F>(
    journal_path: &Path,
    mut commit_db: F,
) -> Result<JournalExecutionResult, String>
where
    F: FnMut(&str, &str, &str, &str) -> Result<(), String>,
{
    let parsed = parse_journal(journal_path)?;
    let mut jw = DurableJournalWriter::open_append(journal_path, parsed.next_seq)
        .map_err(|e| e.to_string())?;
    let mut statuses = Vec::with_capacity(parsed.moves.len());
    let mut errors = Vec::new();
    let mut completed = 0usize;
    let mut failed = 0usize;

    for spec in &parsed.moves {
        let src = Path::new(&spec.source_path);
        let dst = Path::new(&spec.dest_path);
        let (state, tmp_opt, sha_opt) =
            parsed
                .latest
                .get(&spec.media_id)
                .cloned()
                .unwrap_or((MoveState::Pending, None, None));

        let res: Result<(MoveState, String, Option<String>), String> = (|| match state {
            MoveState::Completed => Ok((MoveState::Completed, spec.dest_path.clone(), sha_opt)),
            MoveState::Failed => Ok((MoveState::Failed, spec.source_path.clone(), None)),
            MoveState::DatabaseCommitted => {
                commit_db(
                    &spec.media_id,
                    &spec.source_path,
                    &spec.dest_path,
                    &parsed.batch_id,
                )?;
                jw.transition(
                    &spec.media_id,
                    MoveState::Completed,
                    None,
                    sha_opt.as_deref(),
                    None,
                )
                .map_err(|e| e.to_string())?;
                Ok((MoveState::Completed, spec.dest_path.clone(), sha_opt))
            }
            MoveState::FilesystemCommitted => {
                commit_db(
                    &spec.media_id,
                    &spec.source_path,
                    &spec.dest_path,
                    &parsed.batch_id,
                )?;
                jw.transition(
                    &spec.media_id,
                    MoveState::DatabaseCommitted,
                    None,
                    sha_opt.as_deref(),
                    None,
                )
                .map_err(|e| e.to_string())?;
                jw.transition(
                    &spec.media_id,
                    MoveState::Completed,
                    None,
                    sha_opt.as_deref(),
                    None,
                )
                .map_err(|e| e.to_string())?;
                Ok((MoveState::Completed, spec.dest_path.clone(), sha_opt))
            }
            MoveState::DestinationVerified => {
                if dst.exists() {
                    let dst_sha = sha256_file(dst).map_err(|e| e.to_string())?;
                    if let Some(ref expected) = sha_opt {
                        if &dst_sha != expected {
                            return Err(format!(
                                "Recovery SHA-256 mismatch at {} (expected {expected}, got {dst_sha})",
                                dst.display()
                            ));
                        }
                    } else {
                        return Err(format!(
                            "Cannot verify destination {} without expected SHA-256",
                            dst.display()
                        ));
                    }
                    if src.exists() {
                        let _ = fs::remove_file(src);
                    }
                    commit_db(
                        &spec.media_id,
                        &spec.source_path,
                        &spec.dest_path,
                        &parsed.batch_id,
                    )?;
                    jw.transition(
                        &spec.media_id,
                        MoveState::Completed,
                        None,
                        Some(&dst_sha),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    Ok((MoveState::Completed, spec.dest_path.clone(), Some(dst_sha)))
                } else if let Some(ref tmp) = tmp_opt {
                    let tp = Path::new(tmp);
                    if tp.exists() {
                        fs::rename(tp, dst).map_err(|e| e.to_string())?;
                        if src.exists() {
                            fs::remove_file(src).map_err(|e| e.to_string())?;
                        }
                        commit_db(
                            &spec.media_id,
                            &spec.source_path,
                            &spec.dest_path,
                            &parsed.batch_id,
                        )?;
                        jw.transition(
                            &spec.media_id,
                            MoveState::Completed,
                            None,
                            sha_opt.as_deref(),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                        Ok((MoveState::Completed, spec.dest_path.clone(), sha_opt))
                    } else {
                        Err("Verified temp file missing during recovery".into())
                    }
                } else {
                    Err("Destination missing for DestinationVerified state".into())
                }
            }
            MoveState::Pending | MoveState::Started | MoveState::DestinationStaged => {
                if let Some(ref tmp) = tmp_opt {
                    let _ = fs::remove_file(tmp);
                }
                if src.exists() {
                    // Source is still intact; never infer completion from destination existence alone.
                    Ok((MoveState::Failed, spec.source_path.clone(), None))
                } else if dst.exists() {
                    if let Some(ref expected) = sha_opt {
                        let dst_sha = sha256_file(dst).map_err(|e| e.to_string())?;
                        if &dst_sha != expected {
                            return Err(format!(
                                "Destination SHA-256 mismatch during recovery: {}",
                                dst.display()
                            ));
                        }
                        commit_db(
                            &spec.media_id,
                            &spec.source_path,
                            &spec.dest_path,
                            &parsed.batch_id,
                        )?;
                        jw.transition(
                            &spec.media_id,
                            MoveState::Completed,
                            None,
                            Some(&dst_sha),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                        Ok((MoveState::Completed, spec.dest_path.clone(), Some(dst_sha)))
                    } else {
                        Err(format!(
                            "Source missing and no expected SHA-256 recorded for {}",
                            spec.media_id
                        ))
                    }
                } else {
                    Err(format!(
                        "Neither source nor destination exists for {}",
                        spec.media_id
                    ))
                }
            }
        })();

        match res {
            Ok((st, cur, sha)) => {
                if st == MoveState::Completed {
                    completed += 1;
                }
                statuses.push(MoveRecoveryStatus {
                    media_id: spec.media_id.clone(),
                    final_state: st,
                    current_path: cur,
                    sha256: sha,
                    error: None,
                });
            }
            Err(e) => {
                failed += 1;
                errors.push(e.clone());
                statuses.push(MoveRecoveryStatus {
                    media_id: spec.media_id.clone(),
                    final_state: MoveState::Failed,
                    current_path: spec.source_path.clone(),
                    sha256: None,
                    error: Some(e),
                });
            }
        }
    }

    Ok(JournalExecutionResult {
        batch_id: parsed.batch_id,
        plan_hash: parsed.plan_hash,
        journal_path: journal_path.to_string_lossy().into_owned(),
        completed,
        failed,
        cancelled: false,
        statuses,
        errors,
    })
}

/// Rolls back all `Completed` moves recorded in `journal_path` (`dest_path -> source_path`)
/// with SHA-256 verification and idempotent DB restoration.
pub fn rollback_journal<F>(
    journal_path: &Path,
    mut rollback_db: F,
) -> Result<JournalExecutionResult, String>
where
    F: FnMut(&str, &str, &str) -> Result<(), String>,
{
    let parsed = parse_journal(journal_path)?;
    let mut statuses = Vec::new();
    let mut errors = Vec::new();
    let mut completed = 0usize;
    let mut failed = 0usize;

    for spec in parsed.moves.iter().rev() {
        let (state, _, sha_opt) =
            parsed
                .latest
                .get(&spec.media_id)
                .cloned()
                .unwrap_or((MoveState::Pending, None, None));
        if !matches!(
            state,
            MoveState::Completed | MoveState::DatabaseCommitted | MoveState::FilesystemCommitted
        ) {
            continue;
        }
        let dst = Path::new(&spec.dest_path);
        let src = Path::new(&spec.source_path);
        if !dst.exists() && src.exists() {
            rollback_db(&spec.media_id, &spec.dest_path, &spec.source_path)?;
            completed += 1;
            statuses.push(MoveRecoveryStatus {
                media_id: spec.media_id.clone(),
                final_state: MoveState::Completed,
                current_path: spec.source_path.clone(),
                sha256: sha_opt,
                error: None,
            });
            continue;
        }
        let rb: Result<Option<String>, String> = (|| {
            if !dst.exists() {
                return Err(format!("Missing file to rollback: {}", dst.display()));
            }
            let hash = sha256_file(dst).map_err(|e| e.to_string())?;
            if let Some(ref expected) = sha_opt {
                if &hash != expected {
                    return Err("Rollback SHA-256 mismatch".into());
                }
            }
            if destination_exists_ci(src).map_err(|e| e.to_string())? {
                return Err(format!("Rollback target already exists: {}", src.display()));
            }
            if let Some(p) = src.parent() {
                fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            match fs::rename(dst, src) {
                Ok(()) => {}
                Err(_) => {
                    let (tmp, _) = stage_copy_verified(dst, src).map_err(|e| e.to_string())?;
                    fs::rename(&tmp, src).map_err(|e| e.to_string())?;
                    fs::remove_file(dst).map_err(|e| e.to_string())?;
                }
            }
            rollback_db(&spec.media_id, &spec.dest_path, &spec.source_path)?;
            Ok(Some(hash))
        })();

        match rb {
            Ok(hash) => {
                completed += 1;
                statuses.push(MoveRecoveryStatus {
                    media_id: spec.media_id.clone(),
                    final_state: MoveState::Completed,
                    current_path: spec.source_path.clone(),
                    sha256: hash,
                    error: None,
                });
            }
            Err(e) => {
                failed += 1;
                errors.push(e.clone());
                statuses.push(MoveRecoveryStatus {
                    media_id: spec.media_id.clone(),
                    final_state: MoveState::Failed,
                    current_path: spec.dest_path.clone(),
                    sha256: sha_opt,
                    error: Some(e),
                });
            }
        }
    }

    Ok(JournalExecutionResult {
        batch_id: parsed.batch_id,
        plan_hash: parsed.plan_hash,
        journal_path: journal_path.to_string_lossy().into_owned(),
        completed,
        failed,
        cancelled: false,
        statuses,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate_folder_tree, OrganisationStrategy};

    fn make_plan_on_disk(root: &Path) -> (ImmutableOrganisationPlan, HashMap<String, String>) {
        let dcim = root.join("DCIM");
        fs::create_dir_all(&dcim).unwrap();
        let mut inputs = Vec::new();
        let mut hashes = HashMap::new();
        for (i, name) in ["a.jpg", "b.jpg", "c.jpg"].iter().enumerate() {
            let p = dcim.join(name);
            let bytes = format!("photo-content-{i}-{}", name);
            fs::write(&p, bytes.as_bytes()).unwrap();
            let mid = format!("m{i}");
            hashes.insert(mid.clone(), sha256_file(&p).unwrap());
            inputs.push(OrganiseInput {
                media_id: mid,
                root_id: "r1".into(),
                root_path: root.to_path_buf(),
                source_path: p,
                filename: (*name).to_owned(),
                mime_type: "image/jpeg".into(),
                size_bytes: bytes.len() as u64,
                category: Some("Travel".into()),
                confidence: Some(0.9),
                capture_at: Some(1_700_000_000 + i as i64 * 100),
                ..Default::default()
            });
        }
        let cfg = OrganiseConfig {
            strategy: OrganisationStrategy::CategoryFirst,
            ..Default::default()
        };
        let tree = generate_folder_tree("p1", "r1", &inputs, &cfg, None);
        let plan = build_immutable_plan(&tree, &inputs, root, &cfg);
        (plan, hashes)
    }

    #[test]
    fn crash_recovery_at_every_transition_and_rollback_preserves_sha256() {
        let crash_states = [
            MoveState::Started,
            MoveState::DestinationVerified,
            MoveState::FilesystemCommitted,
            MoveState::DatabaseCommitted,
        ];
        for crash_at in crash_states {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("lib");
            let jdir = tmp.path().join("journals");
            fs::create_dir_all(&root).unwrap();
            let (plan, expected_hashes) = make_plan_on_disk(&root);
            assert_eq!(plan.moves.len(), 3);

            let mut db_paths: HashMap<String, String> = plan
                .moves
                .iter()
                .map(|m| (m.media_id.clone(), m.source_path.clone()))
                .collect();

            let cancel = AtomicBool::new(false);
            let res = execute_plan_with_journal(
                &plan,
                &jdir,
                &cancel,
                |mid, _old, new_p, _bid| {
                    db_paths.insert(mid.to_owned(), new_p.to_owned());
                    Ok(())
                },
                Some(|mid: &str, st: MoveState| {
                    if mid == "m1" && st == crash_at {
                        return Err(format!("INJECTED_CRASH:{st:?}"));
                    }
                    Ok(())
                }),
            );
            assert!(res.is_err(), "expected injected crash at {crash_at:?}");

            // Find the journal file and simulate truncated last line if crashed at Started.
            let jpath = fs::read_dir(&jdir)
                .unwrap()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .next()
                .unwrap();
            if crash_at == MoveState::Started {
                let mut f = OpenOptions::new().append(true).open(&jpath).unwrap();
                f.write_all(b"{\"kind\":\"transition\",\"corrupted_tail")
                    .unwrap();
            }

            let rec = recover_journal(&jpath, |mid, _old, new_p, _bid| {
                db_paths.insert(mid.to_owned(), new_p.to_owned());
                Ok(())
            })
            .unwrap();
            assert!(
                rec.errors.is_empty(),
                "recovery errors at {crash_at:?}: {:?}",
                rec.errors
            );

            // Every moved/unmoved media_id must point to an existing, SHA-256-verified file!
            for (mid, p) in &db_paths {
                let actual_hash = sha256_file(Path::new(p)).unwrap();
                assert_eq!(actual_hash, expected_hashes[mid]);
            }

            // Rollback must restore original paths & hashes.
            let rb = rollback_journal(&jpath, |mid, _from, to_p| {
                db_paths.insert(mid.to_owned(), to_p.to_owned());
                Ok(())
            })
            .unwrap();
            assert!(rb.errors.is_empty());
            for m in &plan.moves {
                assert_eq!(db_paths[&m.media_id], m.source_path);
                assert_eq!(
                    sha256_file(Path::new(&m.source_path)).unwrap(),
                    expected_hashes[&m.media_id]
                );
            }
        }
    }

    #[test]
    fn preflight_blocks_traversal_and_existing_case_insensitive_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        fs::create_dir_all(root.join("Travel")).unwrap();
        let src = root.join("a.jpg");
        fs::write(&src, b"data").unwrap();
        // Existing case-variant at destination
        fs::write(root.join("Travel/A.JPG"), b"existing").unwrap();

        let plan = ImmutableOrganisationPlan {
            plan_id: "p1".into(),
            root_id: "r1".into(),
            root_path: root.to_string_lossy().into_owned(),
            plan_hash: "h".into(),
            moves: vec![PlannedFileMove {
                media_id: "m1".into(),
                root_id: "r1".into(),
                source_path: src.to_string_lossy().into_owned(),
                dest_path: root.join("Travel/a.jpg").to_string_lossy().into_owned(),
                size_bytes: 4,
                expected_sha256: None,
                confidence_band: ConfidenceBand::High,
                reason: "test".into(),
                collision_resolved: false,
            }],
            new_folders: vec![],
            retained_folders: vec![],
            removable_empty_folders: vec![],
            unmovable_files: vec![],
            uncertain_count: 0,
            collision_count: 0,
            estimated_bytes: 4,
            estimated_duration_ms: 1,
        };
        assert!(preflight_plan(&plan).is_err());
    }

    #[test]
    fn journal_corruption_sequence_and_restart_rollback_cases() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        fs::create_dir_all(&root).unwrap();
        let src = root.join("x.jpg");
        let dst = root.join("Travel/x.jpg");
        fs::write(&src, b"real-bytes").unwrap();
        let hash = sha256_file(&src).unwrap();

        let header = serde_json::to_string(&JournalEntry::Header {
            seq: 0,
            batch_id: "b1".into(),
            plan_hash: "ph".into(),
            root_id: "r1".into(),
            root_path: root.to_string_lossy().into_owned(),
            started_at: 1,
            moves: vec![JournalMoveSpec {
                media_id: "m1".into(),
                source_path: src.to_string_lossy().into_owned(),
                dest_path: dst.to_string_lossy().into_owned(),
                size_bytes: 10,
            }],
        })
        .unwrap();
        let t1 = serde_json::to_string(&JournalEntry::Transition {
            seq: 1,
            media_id: "m1".into(),
            state: MoveState::Started,
            tmp_path: None,
            sha256: None,
            error: None,
        })
        .unwrap();
        let t1_dup = t1.clone();
        let t3_gap = serde_json::to_string(&JournalEntry::Transition {
            seq: 3,
            media_id: "m1".into(),
            state: MoveState::Completed,
            tmp_path: None,
            sha256: Some(hash.clone()),
            error: None,
        })
        .unwrap();
        let t2 = serde_json::to_string(&JournalEntry::Transition {
            seq: 2,
            media_id: "m1".into(),
            state: MoveState::DestinationVerified,
            tmp_path: None,
            sha256: Some(hash.clone()),
            error: None,
        })
        .unwrap();

        // 1. Invalid JSON in middle
        let j_mid = tmp.path().join("mid.jsonl");
        fs::write(&j_mid, format!("{header}\n{{bad_json\n{t1}\n")).unwrap();
        assert!(parse_journal(&j_mid).is_err());

        // 2. Duplicate sequence numbers
        let j_dup = tmp.path().join("dup.jsonl");
        fs::write(&j_dup, format!("{header}\n{t1}\n{t1_dup}\n")).unwrap();
        assert!(parse_journal(&j_dup).is_err());

        // 3. Missing sequence numbers
        let j_gap = tmp.path().join("gap.jsonl");
        fs::write(&j_gap, format!("{header}\n{t1}\n{t3_gap}\n")).unwrap();
        assert!(parse_journal(&j_gap).is_err());

        // 4. Reordered records
        let j_reord = tmp.path().join("reord.jsonl");
        fs::write(&j_reord, format!("{header}\n{t2}\n{t1}\n")).unwrap();
        assert!(parse_journal(&j_reord).is_err());

        // 5. Hash mismatch at DestinationVerified
        let j_hash = tmp.path().join("hash.jsonl");
        fs::create_dir_all(dst.parent().unwrap()).unwrap();
        fs::write(&dst, b"tampered-bytes").unwrap();
        let t2_bad = serde_json::to_string(&JournalEntry::Transition {
            seq: 2,
            media_id: "m1".into(),
            state: MoveState::DestinationVerified,
            tmp_path: None,
            sha256: Some(hash.clone()),
            error: None,
        })
        .unwrap();
        fs::write(&j_hash, format!("{header}\n{t1}\n{t2_bad}\n")).unwrap();
        let rec_hash = recover_journal(&j_hash, |_, _, _, _| Ok(())).unwrap();
        assert_eq!(rec_hash.failed, 1);

        // 6. Destination present with source still present (valid hash) -> cleans up src & commits
        fs::write(&dst, b"real-bytes").unwrap();
        let j_both = tmp.path().join("both.jsonl");
        fs::write(&j_both, format!("{header}\n{t1}\n{t2}\n")).unwrap();
        let mut db = String::new();
        let rec_both = recover_journal(&j_both, |_, _, new_p, _| {
            db = new_p.to_owned();
            Ok(())
        })
        .unwrap();
        assert!(rec_both.errors.is_empty());
        assert!(!src.exists() && dst.exists());
        assert_eq!(db, dst.to_string_lossy());

        // Idempotent re-run of completed recovery
        let rec_idem = recover_journal(&j_both, |_, _, _, _| Ok(())).unwrap();
        assert_eq!(rec_idem.completed, 1);

        // 7. Restart during rollback (idempotent rollback re-run)
        let rb1 = rollback_journal(&j_both, |_, _, to_p| {
            db = to_p.to_owned();
            Ok(())
        })
        .unwrap();
        assert_eq!(rb1.completed, 1);
        let rb2 = rollback_journal(&j_both, |_, _, to_p| {
            db = to_p.to_owned();
            Ok(())
        })
        .unwrap();
        assert_eq!(rb2.completed, 1);
        assert!(src.exists() && !dst.exists());

        // 8. Missing both source and destination
        fs::remove_file(&src).unwrap();
        let j_miss = tmp.path().join("miss.jsonl");
        fs::write(&j_miss, format!("{header}\n{t1}\n")).unwrap();
        let rec_miss = recover_journal(&j_miss, |_, _, _, _| Ok(())).unwrap();
        assert_eq!(rec_miss.failed, 1);
    }

    #[test]
    fn cross_volume_recovery_c_to_d_when_available() {
        let d_root = Path::new("D:\\");
        if !d_root.exists() {
            return;
        }
        struct DirGuard(std::path::PathBuf);
        impl Drop for DirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let d_base = d_root.join(format!(".photoagent_m5_{}", uuid::Uuid::new_v4().simple()));
        if fs::create_dir_all(&d_base).is_err() {
            return;
        }
        let _d_guard = DirGuard(d_base.clone());
        let c_tmp = tempfile::tempdir().unwrap();
        let c_src_dir = c_tmp.path().join("src");
        let jdir = c_tmp.path().join("journals");
        fs::create_dir_all(&c_src_dir).unwrap();

        for crash_at in [
            MoveState::Started,
            MoveState::DestinationStaged,
            MoveState::DestinationVerified,
            MoveState::FilesystemCommitted,
            MoveState::DatabaseCommitted,
        ] {
            let sub_d = d_base.join(format!("case_{crash_at:?}"));
            fs::create_dir_all(&sub_d).unwrap();
            let src_file = c_src_dir.join(format!("cv_{crash_at:?}.jpg"));
            let dst_file = sub_d.join("Travel").join(format!("cv_{crash_at:?}.jpg"));
            let payload = format!("cross-volume-payload-{crash_at:?}");
            fs::write(&src_file, payload.as_bytes()).unwrap();
            let expected_hash = sha256_file(&src_file).unwrap();

            let plan = ImmutableOrganisationPlan {
                plan_id: "cv".into(),
                root_id: "r_d".into(),
                root_path: sub_d.to_string_lossy().into_owned(),
                plan_hash: "cv_hash".into(),
                moves: vec![PlannedFileMove {
                    media_id: "m_cv".into(),
                    root_id: "r_d".into(),
                    source_path: src_file.to_string_lossy().into_owned(),
                    dest_path: dst_file.to_string_lossy().into_owned(),
                    size_bytes: payload.len() as u64,
                    expected_sha256: Some(expected_hash.clone()),
                    confidence_band: ConfidenceBand::High,
                    reason: "cross-volume".into(),
                    collision_resolved: false,
                }],
                new_folders: vec![],
                retained_folders: vec![],
                removable_empty_folders: vec![],
                unmovable_files: vec![],
                uncertain_count: 0,
                collision_count: 0,
                estimated_bytes: payload.len() as u64,
                estimated_duration_ms: 10,
            };

            let mut db_path = src_file.to_string_lossy().into_owned();
            let cancel = AtomicBool::new(false);
            let _ = execute_plan_with_journal(
                &plan,
                &jdir,
                &cancel,
                |_, _, new_p, _| {
                    db_path = new_p.to_owned();
                    Ok(())
                },
                Some(|_: &str, st: MoveState| {
                    if st == crash_at {
                        return Err(format!("INJECTED_CRASH:{st:?}"));
                    }
                    Ok(())
                }),
            );

            let jpath = fs::read_dir(&jdir)
                .unwrap()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .max_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
                .unwrap();
            let rec = recover_journal(&jpath, |_, _, new_p, _| {
                db_path = new_p.to_owned();
                Ok(())
            })
            .unwrap();
            assert!(rec.errors.is_empty());
            assert_eq!(sha256_file(Path::new(&db_path)).unwrap(), expected_hash);

            let rb = rollback_journal(&jpath, |_, _, to_p| {
                db_path = to_p.to_owned();
                Ok(())
            })
            .unwrap();
            assert!(rb.errors.is_empty());
            assert_eq!(db_path, src_file.to_string_lossy());
            assert_eq!(sha256_file(&src_file).unwrap(), expected_hash);
            let _ = fs::remove_file(&jpath);
        }
    }
}
