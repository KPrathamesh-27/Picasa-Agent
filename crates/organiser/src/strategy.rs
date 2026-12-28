use crate::{
    enforce_max_depth, sanitize_folder_segment, year_folder, ConfidenceBand, OrganisationStrategy,
    OrganiseConfig, OrganiseInput, ProposedFolderNode, ProposedFolderTree,
};
use chrono::{DateTime, Datelike};
use std::collections::{BTreeMap, HashMap, HashSet};

fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6371.0_f64;
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let a = (dlat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (dlon / 2.0).sin().powi(2);
    2.0 * r * a.sqrt().atan2((1.0 - a).sqrt())
}

fn month_folder(ts: Option<i64>) -> String {
    ts.and_then(|s| DateTime::from_timestamp(s, 0))
        .map(|dt| {
            let name = match dt.month() {
                1 => "January",
                2 => "February",
                3 => "March",
                4 => "April",
                5 => "May",
                6 => "June",
                7 => "July",
                8 => "August",
                9 => "September",
                10 => "October",
                11 => "November",
                _ => "December",
            };
            format!("{:02}-{name}", dt.month())
        })
        .unwrap_or_else(|| "Undated".to_owned())
}

fn event_date_label(ts: i64, has_gps: bool) -> String {
    let date = DateTime::from_timestamp(ts, 0)
        .map(|dt| format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day()))
        .unwrap_or_else(|| "Undated".to_owned());
    if has_gps {
        format!("Trip {date}")
    } else {
        format!("Event {date}")
    }
}

/// Evaluates classification confidence without treating raw CLIP similarity as calibrated probability.
pub fn assess_confidence(item: &OrganiseInput, config: &OrganiseConfig) -> (ConfidenceBand, f32) {
    let raw = item.confidence.unwrap_or(0.0);
    let has_ocr = item
        .ocr_text
        .as_deref()
        .map(|t| !t.trim().is_empty())
        .unwrap_or(false);
    let is_doc_or_screen = matches!(
        item.category.as_deref(),
        Some("Documents" | "Receipts" | "Screenshots")
    );
    let has_faces = !item.face_cluster_ids.is_empty();

    // Multi-signal agreement boost (kept bounded in [0, 1] as a heuristic ranking score, not a probability).
    let mut score = raw;
    if is_doc_or_screen && has_ocr {
        score = (score + 0.15).min(1.0);
    }
    if has_faces
        && matches!(
            item.category.as_deref(),
            Some("People" | "Family" | "Celebrations")
        )
    {
        score = (score + 0.10).min(1.0);
    }

    let band = if item.category.is_none() || item.category.as_deref() == Some("Other") {
        if has_faces {
            ConfidenceBand::Medium
        } else {
            ConfidenceBand::Low
        }
    } else if score >= config.high_confidence_threshold {
        ConfidenceBand::High
    } else if score >= config.medium_confidence_threshold {
        ConfidenceBand::Medium
    } else {
        ConfidenceBand::Low
    };
    (band, score)
}

/// Builds temporal + GPS proximity event labels for media items (`>= min_cluster` items).
/// GPS coordinates alone never invent a city/place name.
fn build_event_map(items: &[&OrganiseInput], config: &OrganiseConfig) -> HashMap<String, String> {
    let mut dated: Vec<&OrganiseInput> = items
        .iter()
        .copied()
        .filter(|i| i.capture_at.or(i.modified_at).is_some())
        .collect();
    dated.sort_by(|a, b| {
        let ta = a.capture_at.or(a.modified_at).unwrap_or(0);
        let tb = b.capture_at.or(b.modified_at).unwrap_or(0);
        ta.cmp(&tb).then_with(|| a.media_id.cmp(&b.media_id))
    });

    let mut clusters: Vec<Vec<&OrganiseInput>> = Vec::new();
    for item in dated {
        let t = item.capture_at.or(item.modified_at).unwrap_or(0);
        let fits = if let Some(last_cluster) = clusters.last() {
            let prev = last_cluster.last().unwrap();
            let prev_t = prev.capture_at.or(prev.modified_at).unwrap_or(0);
            if t - prev_t > config.event_gap_secs {
                false
            } else if let (Some(lat1), Some(lon1), Some(lat2), Some(lon2)) =
                (prev.gps_lat, prev.gps_lon, item.gps_lat, item.gps_lon)
            {
                haversine_km(lat1, lon1, lat2, lon2) <= config.gps_radius_km
            } else {
                true
            }
        } else {
            false
        };
        if fits {
            clusters.last_mut().unwrap().push(item);
        } else {
            clusters.push(vec![item]);
        }
    }

    let mut out = HashMap::new();
    let min_cluster = config.min_folder_files.max(3);
    for c in clusters {
        if c.len() >= min_cluster {
            let start_ts = c[0].capture_at.or(c[0].modified_at).unwrap_or(0);
            let has_gps = c.iter().any(|i| i.gps_lat.is_some() && i.gps_lon.is_some());
            let label = event_date_label(start_ts, has_gps);
            for item in c {
                out.insert(item.media_id.clone(), label.clone());
            }
        }
    }
    out
}

fn category_bucket(item: &OrganiseInput, band: ConfidenceBand, uncertain: &str) -> String {
    if item.mime_type.starts_with("video/") {
        return "Videos".to_owned();
    }
    if band == ConfidenceBand::Low {
        return uncertain.to_owned();
    }
    match item.category.as_deref().unwrap_or("Other") {
        "Receipts" | "Documents" => "Documents".to_owned(),
        "Screenshots" => "Screenshots".to_owned(),
        "Celebrations" | "Family" => "Family & Celebrations".to_owned(),
        "Travel" | "Architecture" => "Travel".to_owned(),
        "Nature" | "Pets" => "Nature".to_owned(),
        "Food" => "Food".to_owned(),
        "Art" => "Art".to_owned(),
        "People" => "People".to_owned(),
        _ if !item.face_cluster_ids.is_empty() => "People".to_owned(),
        _ => uncertain.to_owned(),
    }
}

/// Pure, deterministic, filesystem-free folder hierarchy generator (Stage B).
/// Preserves protected folders and excluded files from `previous_tree` when regenerating.
pub fn generate_folder_tree(
    plan_id: impl Into<String>,
    root_id: impl Into<String>,
    inputs: &[OrganiseInput],
    config: &OrganiseConfig,
    previous_tree: Option<&ProposedFolderTree>,
) -> ProposedFolderTree {
    let plan_id = plan_id.into();
    let root_id = root_id.into();
    let mut tree = ProposedFolderTree::new(&plan_id, &root_id, config.strategy);

    // 1. Preserve user overrides (exclusions + protected folders + uncertain default marker).
    let mut protected_media: HashSet<String> = HashSet::new();
    let mut custom_uncertain_name: Option<String> = None;
    if let Some(prev) = previous_tree {
        tree.excluded_media_ids = prev.excluded_media_ids.clone();
        let protected_ids: HashSet<&str> = prev
            .nodes
            .iter()
            .filter(|n| n.is_protected)
            .map(|n| n.id.as_str())
            .collect();
        for node in &prev.nodes {
            if node.is_uncertain_default {
                custom_uncertain_name = Some(node.name.clone());
            }
            if node.is_protected {
                let mut cloned = node.clone();
                if let Some(ref pid) = cloned.parent_id {
                    if !protected_ids.contains(pid.as_str()) {
                        cloned.parent_id = None;
                    }
                }
                for fid in &cloned.file_ids {
                    protected_media.insert(fid.clone());
                }
                tree.nodes.push(cloned);
            }
        }
    }

    let uncertain_name = sanitize_folder_segment(
        custom_uncertain_name
            .as_deref()
            .unwrap_or(&config.uncertain_folder_name),
    );

    // 2. Sort active inputs deterministically by media_id.
    let mut active: Vec<&OrganiseInput> = inputs
        .iter()
        .filter(|i| {
            !tree.excluded_media_ids.contains(&i.media_id) && !protected_media.contains(&i.media_id)
        })
        .collect();
    active.sort_by(|a, b| a.media_id.cmp(&b.media_id));

    let event_map = build_event_map(&active, config);
    let many_years = active
        .iter()
        .filter_map(|i| i.capture_at.or(i.modified_at))
        .map(|t| year_folder(Some(t)))
        .collect::<HashSet<_>>()
        .len()
        > 1;

    // 3. Assign each active item to deterministic path segments + confidence score.
    let mut buckets: BTreeMap<Vec<String>, Vec<(&OrganiseInput, f32, String)>> = BTreeMap::new();
    for item in active {
        let ts = item.capture_at.or(item.modified_at);
        let year = year_folder(ts);
        let month = month_folder(ts);
        let (band, score) = assess_confidence(item, config);
        let cat = category_bucket(item, band, &uncertain_name);

        let raw_segments: Vec<String> = match config.strategy {
            OrganisationStrategy::DateFirst => vec![year, month],
            OrganisationStrategy::CategoryFirst => vec![cat.clone()],
            OrganisationStrategy::DateAndCategory => vec![year, cat.clone()],
            OrganisationStrategy::EventAndLocationFirst => {
                if let Some(ev) = event_map.get(&item.media_id) {
                    vec!["Events".to_owned(), ev.clone()]
                } else {
                    vec![cat.clone()]
                }
            }
            OrganisationStrategy::FullyAiGenerated => {
                if cat == "Screenshots" || cat == "Documents" || cat == "Videos" {
                    if many_years {
                        vec![cat.clone(), year]
                    } else {
                        vec![cat.clone()]
                    }
                } else if let Some(ev) = event_map.get(&item.media_id) {
                    if many_years {
                        vec![year, "Events".to_owned(), ev.clone()]
                    } else {
                        vec!["Events".to_owned(), ev.clone()]
                    }
                } else if cat == "People" && item.person_names.len() == 1 {
                    let who = sanitize_folder_segment(&item.person_names[0]);
                    if many_years {
                        vec![year, "People".to_owned(), who]
                    } else {
                        vec!["People".to_owned(), who]
                    }
                } else if many_years {
                    vec![year, cat.clone()]
                } else {
                    vec![cat.clone()]
                }
            }
        };

        let sanitized: Vec<String> = raw_segments
            .into_iter()
            .map(|s| sanitize_folder_segment(&s))
            .collect();
        let capped = enforce_max_depth(&sanitized, config.max_depth);
        let rationale = format!("{:?} ({cat}, score {score:.2})", config.strategy);
        buckets
            .entry(capped)
            .or_default()
            .push((item, score, rationale));
    }

    // 4. Materialize non-empty folder nodes deterministically.
    let mut path_to_node_id: HashMap<Vec<String>, String> = HashMap::new();
    for (idx_path, group) in buckets {
        if group.is_empty() {
            continue;
        }
        let mut parent_id: Option<String> = None;
        let mut prefix = Vec::with_capacity(idx_path.len());
        for (depth_i, seg) in idx_path.iter().enumerate() {
            prefix.push(seg.clone());
            if let Some(existing_id) = path_to_node_id.get(&prefix) {
                parent_id = Some(existing_id.clone());
                continue;
            }
            let is_leaf = depth_i + 1 == idx_path.len();
            let node_id = format!("node-{}", path_to_node_id.len() + 1);
            let avg_conf = if is_leaf {
                group.iter().map(|(_, s, _)| *s).sum::<f32>() / group.len() as f32
            } else {
                1.0
            };
            let rationale = if is_leaf {
                group[0].2.clone()
            } else {
                format!("{:?} group", config.strategy)
            };
            let is_uncertain_default = is_leaf && seg.eq_ignore_ascii_case(&uncertain_name);
            tree.nodes.push(ProposedFolderNode {
                id: node_id.clone(),
                parent_id: parent_id.clone(),
                name: seg.clone(),
                is_protected: false,
                is_uncertain_default,
                rationale,
                confidence_avg: avg_conf,
                file_ids: if is_leaf {
                    group.iter().map(|(i, _, _)| i.media_id.clone()).collect()
                } else {
                    Vec::new()
                },
            });
            path_to_node_id.insert(prefix.clone(), node_id.clone());
            parent_id = Some(node_id);
        }
    }

    tree
}

/// Deterministic structural fingerprint for comparing generated trees in tests.
pub fn tree_fingerprint(tree: &ProposedFolderTree) -> String {
    let mut lines: Vec<String> = tree
        .nodes
        .iter()
        .map(|n| {
            format!(
                "{}|{}|{}|{}|{}|{}",
                n.id,
                n.parent_id.as_deref().unwrap_or(""),
                n.name,
                n.is_protected,
                n.is_uncertain_default,
                n.file_ids.join(",")
            )
        })
        .collect();
    lines.sort();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_inputs() -> Vec<OrganiseInput> {
        let root = PathBuf::from("D:/Photos");
        vec![
            OrganiseInput {
                media_id: "m1".into(),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join("DCIM/1.jpg"),
                filename: "1.jpg".into(),
                mime_type: "image/jpeg".into(),
                category: Some("Travel".into()),
                confidence: Some(0.88),
                capture_at: Some(1_700_000_000),
                gps_lat: Some(19.9975),
                gps_lon: Some(73.7898),
                ..Default::default()
            },
            OrganiseInput {
                media_id: "m2".into(),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join("DCIM/2.jpg"),
                filename: "2.jpg".into(),
                mime_type: "image/jpeg".into(),
                category: Some("Travel".into()),
                confidence: Some(0.85),
                capture_at: Some(1_700_000_500),
                gps_lat: Some(19.9980),
                gps_lon: Some(73.7900),
                ..Default::default()
            },
            OrganiseInput {
                media_id: "m3".into(),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join("DCIM/3.jpg"),
                filename: "3.jpg".into(),
                mime_type: "image/jpeg".into(),
                category: Some("Travel".into()),
                confidence: Some(0.82),
                capture_at: Some(1_700_001_000),
                gps_lat: Some(19.9985),
                gps_lon: Some(73.7910),
                ..Default::default()
            },
            OrganiseInput {
                media_id: "m4".into(),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join("loose.png"),
                filename: "loose.png".into(),
                mime_type: "image/png".into(),
                // Missing category, GPS, capture_at -> must stay unknown / Unsorted
                ..Default::default()
            },
            OrganiseInput {
                media_id: "m5".into(),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join("face.jpg"),
                filename: "face.jpg".into(),
                mime_type: "image/jpeg".into(),
                category: Some("Other".into()),
                confidence: Some(0.30),
                face_cluster_ids: vec!["cluster-7".into()],
                capture_at: Some(1_735_000_000),
                ..Default::default()
            },
        ]
    }

    #[test]
    fn determinism_and_strategy_separation_without_empty_folders() {
        let inputs = sample_inputs();
        let cfg = OrganiseConfig::default();
        let t1 = generate_folder_tree("p1", "r1", &inputs, &cfg, None);
        let t2 = generate_folder_tree("p1", "r1", &inputs, &cfg, None);
        assert_eq!(tree_fingerprint(&t1), tree_fingerprint(&t2));

        // Same inputs, different strategies, zero repeated inference
        let cfg_date = OrganiseConfig {
            strategy: OrganisationStrategy::DateFirst,
            ..cfg.clone()
        };
        let t_date = generate_folder_tree("p2", "r1", &inputs, &cfg_date, None);
        assert_ne!(tree_fingerprint(&t1), tree_fingerprint(&t_date));
        // No empty leaf folders created
        assert!(t_date
            .nodes
            .iter()
            .any(|n| n.name == "Undated" && !n.file_ids.is_empty()));
        assert!(!t_date.nodes.iter().any(|n| n.name == "Diwali"));
    }

    #[test]
    fn missing_metadata_routes_to_unsorted_and_face_cluster_groups_without_identity_label() {
        let inputs = sample_inputs();
        let cfg = OrganiseConfig {
            strategy: OrganisationStrategy::CategoryFirst,
            ..Default::default()
        };
        let tree = generate_folder_tree("p1", "r1", &inputs, &cfg, None);
        let unsorted = tree.nodes.iter().find(|n| n.name == "Unsorted").unwrap();
        assert!(unsorted.file_ids.contains(&"m4".to_owned()));
        let people = tree.nodes.iter().find(|n| n.name == "People").unwrap();
        assert!(people.file_ids.contains(&"m5".to_owned()));
    }

    #[test]
    fn regeneration_preserves_protected_folders_and_exclusions() {
        let inputs = sample_inputs();
        let mut prev = ProposedFolderTree::new("p0", "r1", OrganisationStrategy::FullyAiGenerated);
        let prot_id = prev.create_folder(None, "Keep Custom", "User").unwrap();
        prev.move_files(&["m1".into()], &prot_id).unwrap();
        prev.set_protected(&prot_id, true).unwrap();
        prev.exclude_files(&["m4".into()]);

        let regen =
            generate_folder_tree("p1", "r1", &inputs, &OrganiseConfig::default(), Some(&prev));
        assert!(regen.excluded_media_ids.contains("m4"));
        let kept = regen
            .nodes
            .iter()
            .find(|n| n.name == "Keep Custom")
            .unwrap();
        assert!(kept.is_protected);
        assert_eq!(kept.file_ids, vec!["m1"]);
        // m1 and m4 must not appear in other regenerated nodes
        for node in &regen.nodes {
            if node.id != kept.id {
                assert!(!node.file_ids.contains(&"m1".to_owned()));
                assert!(!node.file_ids.contains(&"m4".to_owned()));
            }
        }
    }

    #[test]
    fn large_100k_library_analysis_and_plan_generation() {
        let root = PathBuf::from("D:/Photos");
        let cats = ["Travel", "Nature", "Food", "Screenshots", "Documents"];
        let inputs: Vec<OrganiseInput> = (0..100_000)
            .map(|i| OrganiseInput {
                media_id: format!("m-{i:06}"),
                root_id: "r1".into(),
                root_path: root.clone(),
                source_path: root.join(format!("DCIM/img_{i}.jpg")),
                filename: format!("img_{i}.jpg"),
                mime_type: "image/jpeg".into(),
                size_bytes: 2_000_000,
                category: Some(cats[i % cats.len()].to_owned()),
                confidence: Some(0.80),
                capture_at: Some(1_700_000_000 + (i as i64) * 300),
                ..Default::default()
            })
            .collect();

        let t0 = std::time::Instant::now();
        let report = crate::analyse_library(&inputs);
        let analysis_ms = t0.elapsed().as_millis();

        let t1 = std::time::Instant::now();
        let tree = generate_folder_tree("p100k", "r1", &inputs, &OrganiseConfig::default(), None);
        let plan_ms = t1.elapsed().as_millis();

        assert_eq!(report.total_files, 100_000);
        let total_placed: usize = tree.nodes.iter().map(|n| n.file_ids.len()).sum();
        assert_eq!(total_placed, 100_000);
        assert!(analysis_ms < 5_000, "100k analysis took {analysis_ms}ms");
        assert!(plan_ms < 5_000, "100k plan took {plan_ms}ms");
    }
}
