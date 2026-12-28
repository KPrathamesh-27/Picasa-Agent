use crate::{is_generic_folder, year_folder, OrganiseInput};
use chrono::{DateTime, Datelike};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OrganisationStrategy {
    #[default]
    FullyAiGenerated,
    DateFirst,
    CategoryFirst,
    DateAndCategory,
    EventAndLocationFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceBand {
    High,
    Medium,
    #[default]
    Low,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganiseConfig {
    pub strategy: OrganisationStrategy,
    pub max_depth: usize,
    pub min_folder_files: usize,
    pub high_confidence_threshold: f32,
    pub medium_confidence_threshold: f32,
    pub uncertain_folder_name: String,
    pub gps_radius_km: f64,
    pub event_gap_secs: i64,
}

impl Default for OrganiseConfig {
    fn default() -> Self {
        Self {
            strategy: OrganisationStrategy::FullyAiGenerated,
            max_depth: 4,
            min_folder_files: 3,
            high_confidence_threshold: 0.72,
            medium_confidence_threshold: 0.45,
            uncertain_folder_name: "Unsorted".to_owned(),
            gps_radius_km: 15.0,
            event_gap_secs: 86_400,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    RootDump,
    GenericDumpFolder,
    DeepNesting,
    DuplicateHeavyFolder,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderIssue {
    pub kind: IssueKind,
    pub folder_path: String,
    pub affected_files: usize,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventClusterSummary {
    pub label: String,
    pub file_count: usize,
    pub start_ts: Option<i64>,
    pub end_ts: Option<i64>,
    pub has_gps: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryAnalysisReport {
    pub total_files: usize,
    pub total_bytes: u64,
    pub total_folders: usize,
    pub max_folder_depth: usize,
    pub by_year_month: BTreeMap<String, usize>,
    pub by_category: BTreeMap<String, usize>,
    pub by_media_kind: BTreeMap<String, usize>,
    pub unclassified_count: usize,
    pub duplicate_group_count: usize,
    pub duplicate_extra_files: usize,
    pub event_clusters: Vec<EventClusterSummary>,
    pub issues: Vec<FolderIssue>,
}

/// Sanitizes a single folder name for Windows/POSIX: preserves Unicode, strips invalid chars
/// and trailing dots/spaces, and avoids Windows reserved device names.
pub fn sanitize_folder_segment(raw: &str) -> String {
    let mut clean: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    clean = clean.trim().trim_end_matches(['.', ' ']).to_owned();
    if clean.is_empty() {
        return "Other".to_owned();
    }
    let stem = clean.split('.').next().unwrap_or(&clean);
    if WINDOWS_RESERVED_NAMES.contains(&stem.to_ascii_uppercase().as_str()) {
        clean.push('_');
    }
    clean
}

/// Caps folder nesting to `max_depth` by joining excess trailing segments with `" - "`.
pub fn enforce_max_depth(segments: &[String], max_depth: usize) -> Vec<String> {
    let depth = max_depth.max(1);
    if segments.len() <= depth {
        return segments.to_vec();
    }
    let mut out = segments[..depth - 1].to_vec();
    out.push(sanitize_folder_segment(&segments[depth - 1..].join(" - ")));
    out
}

/// Deduplicates a destination path using case-insensitive tracking (preventing Windows collisions).
pub fn dedupe_dest_ci(dest: &Path, used_lower: &mut HashSet<String>) -> std::path::PathBuf {
    let key = dest.to_string_lossy().to_ascii_lowercase();
    if !used_lower.contains(&key) && !dest.exists() {
        used_lower.insert(key);
        return dest.to_path_buf();
    }
    let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = dest
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let parent = dest.parent().unwrap_or_else(|| Path::new(""));
    for i in 1..10_000 {
        let cand = parent.join(format!("{stem} ({i}){ext}"));
        let cand_key = cand.to_string_lossy().to_ascii_lowercase();
        if !used_lower.contains(&cand_key) && !cand.exists() {
            used_lower.insert(cand_key);
            return cand;
        }
    }
    dest.to_path_buf()
}

/// Stage A: Read-only analysis of existing library metadata, tags, duplicates, and folder issues.
pub fn analyse_library(inputs: &[OrganiseInput]) -> LibraryAnalysisReport {
    let mut by_year_month: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_category: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_media_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut folder_counts: HashMap<String, usize> = HashMap::new();
    let mut folder_dups: HashMap<String, usize> = HashMap::new();
    let mut dup_groups: HashMap<&str, usize> = HashMap::new();
    let mut root_dump_count = 0usize;
    let mut root_label = String::new();
    let mut max_folder_depth = 0usize;
    let mut total_bytes = 0u64;
    let mut unclassified_count = 0usize;

    for item in inputs {
        total_bytes = total_bytes.saturating_add(item.size_bytes);
        let ts = item.capture_at.or(item.modified_at);
        let ym = ts
            .and_then(|s| DateTime::from_timestamp(s, 0))
            .map(|dt| format!("{:04}-{:02}", dt.year(), dt.month()))
            .unwrap_or_else(|| "Undated".to_owned());
        *by_year_month.entry(ym).or_default() += 1;

        let cat = item.category.as_deref().unwrap_or("Unclassified");
        if item.category.is_none() || cat == "Other" {
            unclassified_count += 1;
        }
        *by_category.entry(cat.to_owned()).or_default() += 1;

        let kind = if item.mime_type.starts_with("video/") {
            "video"
        } else {
            "image"
        };
        *by_media_kind.entry(kind.to_owned()).or_default() += 1;

        if let Some(gid) = item.duplicate_group_id.as_deref() {
            *dup_groups.entry(gid).or_default() += 1;
        }

        if let Some(parent) = item.source_path.parent() {
            let p_str = parent.to_string_lossy().into_owned();
            *folder_counts.entry(p_str.clone()).or_default() += 1;
            if item.duplicate_group_id.is_some() {
                *folder_dups.entry(p_str).or_default() += 1;
            }
            if parent == item.root_path {
                root_dump_count += 1;
                if root_label.is_empty() {
                    root_label = item.root_path.to_string_lossy().into_owned();
                }
            }
            if let Ok(rel) = parent.strip_prefix(&item.root_path) {
                let depth = rel.components().count();
                if depth > max_folder_depth {
                    max_folder_depth = depth;
                }
            }
        }
    }

    let duplicate_group_count = dup_groups.values().filter(|&&c| c > 1).count();
    let duplicate_extra_files: usize = dup_groups
        .values()
        .filter(|&&c| c > 1)
        .map(|&c| c - 1)
        .sum();

    // Group items with timestamps into coarse 24h event/travel clusters when >= 4 files share a day.
    let mut dated: Vec<&OrganiseInput> = inputs
        .iter()
        .filter(|i| i.capture_at.or(i.modified_at).is_some())
        .collect();
    dated.sort_by_key(|i| i.capture_at.or(i.modified_at).unwrap_or(0));
    let mut event_clusters = Vec::new();
    let mut cur_start = 0i64;
    let mut cur_end = 0i64;
    let mut cur_count = 0usize;
    let mut cur_gps = false;
    for item in dated {
        let t = item.capture_at.or(item.modified_at).unwrap_or(0);
        if cur_count == 0 {
            cur_start = t;
            cur_end = t;
            cur_count = 1;
            cur_gps = item.gps_lat.is_some() && item.gps_lon.is_some();
        } else if t - cur_end <= 86_400 {
            cur_end = t;
            cur_count += 1;
            cur_gps |= item.gps_lat.is_some() && item.gps_lon.is_some();
        } else {
            if cur_count >= 4 {
                event_clusters.push(EventClusterSummary {
                    label: format!("Event {}", year_folder(Some(cur_start))),
                    file_count: cur_count,
                    start_ts: Some(cur_start),
                    end_ts: Some(cur_end),
                    has_gps: cur_gps,
                });
            }
            cur_start = t;
            cur_end = t;
            cur_count = 1;
            cur_gps = item.gps_lat.is_some() && item.gps_lon.is_some();
        }
    }
    if cur_count >= 4 {
        event_clusters.push(EventClusterSummary {
            label: format!("Event {}", year_folder(Some(cur_start))),
            file_count: cur_count,
            start_ts: Some(cur_start),
            end_ts: Some(cur_end),
            has_gps: cur_gps,
        });
    }

    let mut issues = Vec::new();
    if root_dump_count > 0 {
        issues.push(FolderIssue {
            kind: IssueKind::RootDump,
            folder_path: root_label,
            affected_files: root_dump_count,
            summary: format!("{root_dump_count} loose file(s) directly in library root"),
        });
    }
    for (folder, count) in &folder_counts {
        let name = Path::new(folder)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if is_generic_folder(name) {
            issues.push(FolderIssue {
                kind: IssueKind::GenericDumpFolder,
                folder_path: folder.clone(),
                affected_files: *count,
                summary: format!("Generic dump folder '{name}' ({count} files)"),
            });
        }
        if let Some(&dups) = folder_dups.get(folder) {
            if dups >= 5 && dups * 2 >= *count {
                issues.push(FolderIssue {
                    kind: IssueKind::DuplicateHeavyFolder,
                    folder_path: folder.clone(),
                    affected_files: dups,
                    summary: format!("{dups} of {count} files are in duplicate groups"),
                });
            }
        }
    }
    if max_folder_depth > 4 {
        issues.push(FolderIssue {
            kind: IssueKind::DeepNesting,
            folder_path: String::new(),
            affected_files: 0,
            summary: format!("Folder nesting reaches {max_folder_depth} levels (recommended <= 4)"),
        });
    }

    LibraryAnalysisReport {
        total_files: inputs.len(),
        total_bytes,
        total_folders: folder_counts.len(),
        max_folder_depth,
        by_year_month,
        by_category,
        by_media_kind,
        unclassified_count,
        duplicate_group_count,
        duplicate_extra_files,
        event_clusters,
        issues,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposedFolderNode {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub is_protected: bool,
    pub is_uncertain_default: bool,
    pub rationale: String,
    pub confidence_avg: f32,
    pub file_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderNodeStats {
    pub file_count: usize,
    pub subfolder_count: usize,
    pub file_types: BTreeMap<String, usize>,
    pub date_range: Option<(i64, i64)>,
    pub top_tags: Vec<String>,
    pub confidence_avg: f32,
    pub sample_media_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposedFolderTree {
    pub plan_id: String,
    pub root_id: String,
    pub strategy: OrganisationStrategy,
    pub nodes: Vec<ProposedFolderNode>,
    pub excluded_media_ids: HashSet<String>,
}

impl ProposedFolderTree {
    pub fn new(
        plan_id: impl Into<String>,
        root_id: impl Into<String>,
        strategy: OrganisationStrategy,
    ) -> Self {
        Self {
            plan_id: plan_id.into(),
            root_id: root_id.into(),
            strategy,
            nodes: Vec::new(),
            excluded_media_ids: HashSet::new(),
        }
    }

    fn has_sibling_ci(&self, parent_id: Option<&str>, name: &str, ignore_id: Option<&str>) -> bool {
        let target = name.to_ascii_lowercase();
        self.nodes.iter().any(|n| {
            Some(n.id.as_str()) != ignore_id
                && n.parent_id.as_deref() == parent_id
                && n.name.to_ascii_lowercase() == target
        })
    }

    fn is_descendant(&self, candidate_id: &str, ancestor_id: &str) -> bool {
        let mut cur = Some(candidate_id);
        while let Some(id) = cur {
            if id == ancestor_id {
                return true;
            }
            cur = self
                .nodes
                .iter()
                .find(|n| n.id == id)
                .and_then(|n| n.parent_id.as_deref());
        }
        false
    }

    pub fn create_folder(
        &mut self,
        parent_id: Option<String>,
        name: &str,
        rationale: impl Into<String>,
    ) -> Result<String, String> {
        if let Some(ref pid) = parent_id {
            if !self.nodes.iter().any(|n| &n.id == pid) {
                return Err(format!("Parent folder '{pid}' not found"));
            }
        }
        let clean = sanitize_folder_segment(name);
        if self.has_sibling_ci(parent_id.as_deref(), &clean, None) {
            return Err(format!("Sibling folder '{clean}' already exists"));
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.nodes.push(ProposedFolderNode {
            id: id.clone(),
            parent_id,
            name: clean,
            is_protected: false,
            is_uncertain_default: false,
            rationale: rationale.into(),
            confidence_avg: 1.0,
            file_ids: Vec::new(),
        });
        Ok(id)
    }

    pub fn rename_folder(&mut self, folder_id: &str, new_name: &str) -> Result<(), String> {
        let clean = sanitize_folder_segment(new_name);
        let parent_id = self
            .nodes
            .iter()
            .find(|n| n.id == folder_id)
            .ok_or_else(|| format!("Folder '{folder_id}' not found"))?
            .parent_id
            .clone();
        if self.has_sibling_ci(parent_id.as_deref(), &clean, Some(folder_id)) {
            return Err(format!("Sibling folder '{clean}' already exists"));
        }
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == folder_id) {
            node.name = clean;
        }
        Ok(())
    }

    pub fn delete_empty_folder(&mut self, folder_id: &str) -> Result<(), String> {
        let has_children = self
            .nodes
            .iter()
            .any(|n| n.parent_id.as_deref() == Some(folder_id));
        if has_children {
            return Err("Cannot delete folder with subfolders".into());
        }
        let idx = self
            .nodes
            .iter()
            .position(|n| n.id == folder_id)
            .ok_or_else(|| format!("Folder '{folder_id}' not found"))?;
        if self.nodes[idx].is_protected {
            return Err("Cannot delete protected folder".into());
        }
        if !self.nodes[idx].file_ids.is_empty() {
            return Err("Cannot delete non-empty folder".into());
        }
        self.nodes.remove(idx);
        Ok(())
    }

    pub fn move_folder(
        &mut self,
        folder_id: &str,
        new_parent_id: Option<String>,
    ) -> Result<(), String> {
        if let Some(ref pid) = new_parent_id {
            if self.is_descendant(pid, folder_id) {
                return Err("Cannot move folder into itself or a descendant".into());
            }
            if !self.nodes.iter().any(|n| &n.id == pid) {
                return Err(format!("Target parent '{pid}' not found"));
            }
        }
        let name = self
            .nodes
            .iter()
            .find(|n| n.id == folder_id)
            .ok_or_else(|| format!("Folder '{folder_id}' not found"))?
            .name
            .clone();
        if self.has_sibling_ci(new_parent_id.as_deref(), &name, Some(folder_id)) {
            return Err(format!("Target already has a folder named '{name}'"));
        }
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == folder_id) {
            node.parent_id = new_parent_id;
        }
        Ok(())
    }

    pub fn merge_folders(&mut self, source_id: &str, target_id: &str) -> Result<(), String> {
        if source_id == target_id {
            return Err("Cannot merge a folder into itself".into());
        }
        if self.is_descendant(target_id, source_id) {
            return Err("Cannot merge a folder into its own descendant".into());
        }
        let src_idx = self
            .nodes
            .iter()
            .position(|n| n.id == source_id)
            .ok_or_else(|| format!("Source folder '{source_id}' not found"))?;
        if self.nodes[src_idx].is_protected {
            return Err("Cannot merge protected source folder".into());
        }
        let moved_files = std::mem::take(&mut self.nodes[src_idx].file_ids);
        self.nodes.remove(src_idx);
        for n in &mut self.nodes {
            if n.parent_id.as_deref() == Some(source_id) {
                n.parent_id = Some(target_id.to_owned());
            }
        }
        let target = self
            .nodes
            .iter_mut()
            .find(|n| n.id == target_id)
            .ok_or_else(|| format!("Target folder '{target_id}' not found"))?;
        for fid in moved_files {
            if !target.file_ids.contains(&fid) {
                target.file_ids.push(fid);
            }
        }
        Ok(())
    }

    pub fn split_folder(
        &mut self,
        folder_id: &str,
        groups: Vec<(String, Vec<String>)>,
    ) -> Result<Vec<String>, String> {
        let mut created = Vec::new();
        for (name, fids) in groups {
            let child_id =
                self.create_folder(Some(folder_id.to_owned()), &name, "Split category")?;
            self.move_files(&fids, &child_id)?;
            created.push(child_id);
        }
        Ok(created)
    }

    pub fn move_files(
        &mut self,
        media_ids: &[String],
        target_folder_id: &str,
    ) -> Result<(), String> {
        if !self.nodes.iter().any(|n| n.id == target_folder_id) {
            return Err(format!("Target folder '{target_folder_id}' not found"));
        }
        let id_set: HashSet<&str> = media_ids.iter().map(String::as_str).collect();
        for node in &mut self.nodes {
            if node.id != target_folder_id {
                node.file_ids.retain(|id| !id_set.contains(id.as_str()));
            }
        }
        if let Some(target) = self.nodes.iter_mut().find(|n| n.id == target_folder_id) {
            for id in media_ids {
                if !target.file_ids.contains(id) {
                    target.file_ids.push(id.clone());
                }
            }
        }
        Ok(())
    }

    pub fn exclude_files(&mut self, media_ids: &[String]) {
        let id_set: HashSet<&str> = media_ids.iter().map(String::as_str).collect();
        for node in &mut self.nodes {
            node.file_ids.retain(|id| !id_set.contains(id.as_str()));
        }
        self.excluded_media_ids.extend(media_ids.iter().cloned());
    }

    pub fn set_protected(&mut self, folder_id: &str, protected: bool) -> Result<(), String> {
        let node = self
            .nodes
            .iter_mut()
            .find(|n| n.id == folder_id)
            .ok_or_else(|| format!("Folder '{folder_id}' not found"))?;
        node.is_protected = protected;
        Ok(())
    }

    pub fn set_uncertain_default(&mut self, folder_id: &str) -> Result<(), String> {
        if !self.nodes.iter().any(|n| n.id == folder_id) {
            return Err(format!("Folder '{folder_id}' not found"));
        }
        for node in &mut self.nodes {
            node.is_uncertain_default = node.id == folder_id;
        }
        Ok(())
    }

    pub fn folder_stats(
        &self,
        folder_id: &str,
        inputs_by_id: &HashMap<&str, &OrganiseInput>,
    ) -> Option<FolderNodeStats> {
        let node = self.nodes.iter().find(|n| n.id == folder_id)?;
        let subfolder_count = self
            .nodes
            .iter()
            .filter(|n| n.parent_id.as_deref() == Some(folder_id))
            .count();
        let mut file_types: BTreeMap<String, usize> = BTreeMap::new();
        let mut tag_counts: HashMap<String, usize> = HashMap::new();
        let mut min_ts: Option<i64> = None;
        let mut max_ts: Option<i64> = None;
        for fid in &node.file_ids {
            if let Some(inp) = inputs_by_id.get(fid.as_str()) {
                let ext = Path::new(&inp.filename)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("unknown")
                    .to_ascii_lowercase();
                *file_types.entry(ext).or_default() += 1;
                if let Some(t) = inp.capture_at.or(inp.modified_at) {
                    min_ts = Some(min_ts.map_or(t, |m| m.min(t)));
                    max_ts = Some(max_ts.map_or(t, |m| m.max(t)));
                }
                for tag in &inp.tags {
                    *tag_counts.entry(tag.clone()).or_default() += 1;
                }
            }
        }
        let mut tags_vec: Vec<(String, usize)> = tag_counts.into_iter().collect();
        tags_vec.sort_by(|a, b| b.1.cmp(&a.1));
        Some(FolderNodeStats {
            file_count: node.file_ids.len(),
            subfolder_count,
            file_types,
            date_range: min_ts.zip(max_ts),
            top_tags: tags_vec.into_iter().take(6).map(|(t, _)| t).collect(),
            confidence_avg: node.confidence_avg,
            sample_media_ids: node.file_ids.iter().take(8).cloned().collect(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TreeMutationOp {
    CreateFolder {
        parent_id: Option<String>,
        name: String,
    },
    RenameFolder {
        folder_id: String,
        new_name: String,
    },
    DeleteEmptyFolder {
        folder_id: String,
    },
    MoveFolder {
        folder_id: String,
        new_parent_id: Option<String>,
    },
    MergeFolders {
        source_id: String,
        target_id: String,
    },
    SplitFolder {
        folder_id: String,
        groups: Vec<(String, Vec<String>)>,
    },
    MoveFiles {
        media_ids: Vec<String>,
        target_folder_id: String,
    },
    ExcludeFiles {
        media_ids: Vec<String>,
    },
    SetProtected {
        folder_id: String,
        protected: bool,
    },
    SetUncertainDefault {
        folder_id: String,
    },
}

pub fn apply_tree_mutation(
    tree: &mut ProposedFolderTree,
    op: TreeMutationOp,
) -> Result<(), String> {
    match op {
        TreeMutationOp::CreateFolder { parent_id, name } => {
            tree.create_folder(parent_id, &name, "User created")?;
            Ok(())
        }
        TreeMutationOp::RenameFolder {
            folder_id,
            new_name,
        } => tree.rename_folder(&folder_id, &new_name),
        TreeMutationOp::DeleteEmptyFolder { folder_id } => tree.delete_empty_folder(&folder_id),
        TreeMutationOp::MoveFolder {
            folder_id,
            new_parent_id,
        } => tree.move_folder(&folder_id, new_parent_id),
        TreeMutationOp::MergeFolders {
            source_id,
            target_id,
        } => tree.merge_folders(&source_id, &target_id),
        TreeMutationOp::SplitFolder { folder_id, groups } => {
            tree.split_folder(&folder_id, groups)?;
            Ok(())
        }
        TreeMutationOp::MoveFiles {
            media_ids,
            target_folder_id,
        } => tree.move_files(&media_ids, &target_folder_id),
        TreeMutationOp::ExcludeFiles { media_ids } => {
            tree.exclude_files(&media_ids);
            Ok(())
        }
        TreeMutationOp::SetProtected {
            folder_id,
            protected,
        } => tree.set_protected(&folder_id, protected),
        TreeMutationOp::SetUncertainDefault { folder_id } => tree.set_uncertain_default(&folder_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn sanitizes_windows_reserved_unicode_and_depth_limits() {
        assert_eq!(sanitize_folder_segment("CON"), "CON_");
        assert_eq!(sanitize_folder_segment("aux.txt"), "aux.txt_");
        assert_eq!(sanitize_folder_segment("Goa: Trip?.. "), "Goa_ Trip_");
        assert_eq!(sanitize_folder_segment("Diwali 🪔"), "Diwali 🪔");
        let capped = enforce_max_depth(
            &[
                "2024".into(),
                "Travel".into(),
                "India".into(),
                "MH".into(),
                "Ellora".into(),
            ],
            4,
        );
        assert_eq!(capped, vec!["2024", "Travel", "India", "MH - Ellora"]);
    }

    #[test]
    fn dedupes_case_insensitively_for_windows() {
        let mut used = HashSet::new();
        let d1 = dedupe_dest_ci(Path::new("D:/Lib/IMG_1.jpg"), &mut used);
        let d2 = dedupe_dest_ci(Path::new("D:/Lib/img_1.JPG"), &mut used);
        assert_eq!(d1, PathBuf::from("D:/Lib/IMG_1.jpg"));
        assert_eq!(d2, PathBuf::from("D:/Lib/img_1 (1).JPG"));
    }

    #[test]
    fn tree_mutations_prevent_cycles_collisions_and_protect_folders() {
        let mut tree = ProposedFolderTree::new("p1", "r1", OrganisationStrategy::FullyAiGenerated);
        let travel = tree.create_folder(None, "Travel", "AI").unwrap();
        let goa = tree
            .create_folder(Some(travel.clone()), "Goa", "AI")
            .unwrap();
        assert!(tree.create_folder(None, "travel", "dup").is_err());
        assert!(tree.move_folder(&travel, Some(goa.clone())).is_err());
        tree.move_files(&["m1".into(), "m2".into()], &goa).unwrap();
        assert!(tree.delete_empty_folder(&goa).is_err());
        tree.set_protected(&goa, true).unwrap();
        assert!(tree.merge_folders(&goa, &travel).is_err());
        tree.set_uncertain_default(&travel).unwrap();
        assert!(
            tree.nodes
                .iter()
                .find(|n| n.id == travel)
                .unwrap()
                .is_uncertain_default
        );
    }

    #[test]
    fn analyse_library_reports_counts_duplicates_and_issues() {
        let root = PathBuf::from("D:/Photos");
        let inputs = vec![
            OrganiseInput {
                media_id: "1".into(),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join("loose.jpg"),
                filename: "loose.jpg".into(),
                mime_type: "image/jpeg".into(),
                size_bytes: 1000,
                duplicate_group_id: Some("dg1".into()),
                ..Default::default()
            },
            OrganiseInput {
                media_id: "2".into(),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join("DCIM/dup.jpg"),
                filename: "dup.jpg".into(),
                mime_type: "image/jpeg".into(),
                size_bytes: 1000,
                category: Some("Travel".into()),
                duplicate_group_id: Some("dg1".into()),
                ..Default::default()
            },
        ];
        let rep = analyse_library(&inputs);
        assert_eq!(rep.total_files, 2);
        assert_eq!(rep.total_bytes, 2000);
        assert_eq!(rep.unclassified_count, 1);
        assert_eq!(rep.duplicate_group_count, 1);
        assert_eq!(rep.duplicate_extra_files, 1);
        assert!(rep.issues.iter().any(|i| i.kind == IssueKind::RootDump));
        assert!(rep
            .issues
            .iter()
            .any(|i| i.kind == IssueKind::GenericDumpFolder));
    }
}
