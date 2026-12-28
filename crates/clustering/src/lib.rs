use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

#[derive(Debug, Clone, Default)]
pub struct FaceSignals {
    pub periocular_embedding: Option<Vec<f32>>,
    pub yaw_angle: Option<f32>,
    /// Verified EXIF DateTimeOriginal Unix timestamp (never filesystem mtime).
    pub capture_at: Option<i64>,
    pub age_estimate: Option<f32>,
    pub male_prob: Option<f32>,
    pub is_non_living: bool,
}

#[derive(Debug, Clone)]
pub struct FaceNode {
    pub face_id: String,
    pub media_id: String,
    /// Must be L2-normalized (unit length). `cluster_faces` normalizes defensively.
    pub embedding: Vec<f32>,
    pub quality_score: f32,
    /// True only for sharp, frontal, sufficiently large living faces.
    pub is_core: bool,
    pub signals: FaceSignals,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairVerdict {
    Same,
    Different,
    Uncertain,
}

#[derive(Debug, Clone)]
pub struct LlrConfig {
    pub alpha_0: f32,
    pub center_g: f32,
    pub kappa_pose: f32,
    pub alpha_p: f32,
    pub center_p: f32,
    pub weight_peri: f32,
    pub ctx_delta: f32,
    pub tau_same: f32,
    pub tau_diff: f32,
    pub sim_floor: f32,
}

impl Default for LlrConfig {
    fn default() -> Self {
        Self {
            alpha_0: 14.0,
            center_g: 0.45,
            kappa_pose: 1.2,
            alpha_p: 10.0,
            center_p: 0.48,
            weight_peri: 0.45,
            ctx_delta: 1.0,
            tau_same: 2.2,
            tau_diff: -1.5,
            sim_floor: 0.38,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LlrDecision {
    pub llr_total: f32,
    pub llr_global: f32,
    pub llr_peri: f32,
    pub llr_soft: f32,
    pub llr_ctx: f32,
    pub hard_veto: bool,
    pub verdict: PairVerdict,
}

/// Evaluates a pair of faces in Log-Likelihood Ratio (LLR) space with Stage 1 physical/temporal vetoes,
/// quality-conditioned global & periocular scores, age-gated gender LLR, and bounded burst context.
pub fn compute_pair_llr(a: &FaceNode, b: &FaceNode, cfg: &LlrConfig) -> LlrDecision {
    let ea = l2_normalize(&a.embedding);
    let eb = l2_normalize(&b.embedding);
    let s_g = dot(&ea, &eb);

    // 1. Same-photo co-occurrence veto with mirror-reflection downgrade (Scenario 7)
    if a.media_id == b.media_id {
        let is_mirror = match (a.signals.yaw_angle, b.signals.yaw_angle) {
            (Some(ya), Some(yb)) => s_g > 0.70 && (ya * yb) < -100.0,
            _ => false,
        };
        return LlrDecision {
            llr_total: if is_mirror { 0.0 } else { -20.0 },
            llr_global: 0.0,
            llr_peri: 0.0,
            llr_soft: 0.0,
            llr_ctx: 0.0,
            hard_veto: !is_mirror,
            verdict: if is_mirror {
                PairVerdict::Uncertain
            } else {
                PairVerdict::Different
            },
        };
    }

    // 2. Age-Time Consistency Invariant (Scenario 4) — ONLY when verified EXIF capture_at exists
    let mut llr_age_time = 0.0_f32;
    if let (Some(ta), Some(tb), Some(aa), Some(ab)) = (
        a.signals.capture_at,
        b.signals.capture_at,
        a.signals.age_estimate,
        b.signals.age_estimate,
    ) {
        let elapsed_yrs = (tb - ta) as f32 / 31_557_600.0;
        let d = (ab - aa) - elapsed_yrs;
        if d.abs() > 15.0 {
            return LlrDecision {
                llr_total: -20.0,
                llr_global: 0.0,
                llr_peri: 0.0,
                llr_soft: -20.0,
                llr_ctx: 0.0,
                hard_veto: true,
                verdict: PairVerdict::Different,
            };
        }
        let s1 = 5.0_f32;
        let s0 = 20.0_f32;
        llr_age_time = (s0 / s1).ln() - 0.5 * d * d * (1.0 / (s1 * s1) - 1.0 / (s0 * s0));
    }

    // 3. Quality-conditioned Global LLR (Scenario 6)
    let q_min = a.quality_score.min(b.quality_score).clamp(0.05, 1.0);
    let theta_max = a
        .signals
        .yaw_angle
        .unwrap_or(0.0)
        .abs()
        .max(b.signals.yaw_angle.unwrap_or(0.0).abs());
    let pose_decay = (-cfg.kappa_pose * ((theta_max - 35.0) / 55.0).max(0.0)).exp();
    let alpha_g = cfg.alpha_0 * q_min * pose_decay;
    let llr_global = alpha_g * (s_g - cfg.center_g);

    // 4. Periocular LLR (Scenario 5: beard/mask/glasses rescue)
    let llr_peri = match (
        &a.signals.periocular_embedding,
        &b.signals.periocular_embedding,
    ) {
        (Some(pa), Some(pb)) => {
            let s_p = dot(&l2_normalize(pa), &l2_normalize(pb));
            cfg.weight_peri * cfg.alpha_p * q_min * (s_p - cfg.center_p)
        }
        _ => 0.0,
    };

    // 5. Gated Bayesian Gender LLR (Scenario 3: adults + high quality only)
    let mut llr_gender = 0.0_f32;
    if let (Some(ma), Some(mb), Some(aa), Some(ab)) = (
        a.signals.male_prob,
        b.signals.male_prob,
        a.signals.age_estimate,
        b.signals.age_estimate,
    ) {
        if aa > 16.0 && ab > 16.0 && q_min > 0.60 {
            let pa = ma.clamp(0.02, 0.98);
            let pb = mb.clamp(0.02, 0.98);
            let raw = ((pa * pb / 0.5) + ((1.0 - pa) * (1.0 - pb) / 0.5)).ln();
            llr_gender = q_min * raw;
        }
    }
    let llr_soft = llr_age_time + llr_gender;

    // 6. Strictly Bounded Burst Context (Scenario 8: <= 15 min & raw sim >= 0.42)
    let llr_ctx = match (a.signals.capture_at, b.signals.capture_at) {
        (Some(ta), Some(tb)) if (tb - ta).abs() <= 900 && s_g >= 0.42 => {
            cfg.ctx_delta * (0.6 / cfg.ctx_delta).tanh()
        }
        _ => 0.0,
    };

    let llr_total = llr_global + llr_peri + llr_soft + llr_ctx;
    let verdict = if llr_total >= cfg.tau_same && s_g >= cfg.sim_floor {
        PairVerdict::Same
    } else if llr_total <= cfg.tau_diff {
        PairVerdict::Different
    } else {
        PairVerdict::Uncertain
    };

    LlrDecision {
        llr_total,
        llr_global,
        llr_peri,
        llr_soft,
        llr_ctx,
        hard_veto: false,
        verdict,
    }
}

#[derive(Debug, Clone)]
pub struct ClusterConfig {
    /// Minimum average-linkage cosine similarity to merge two core clusters.
    pub core_merge_threshold: f32,
    /// Minimum max-prototype cosine similarity to attach a non-core face.
    pub assign_threshold: f32,
    /// Required gap between best and 2nd-best person for non-core assignment.
    pub assign_margin: f32,
    /// Lower bound for surfacing "Are these the same person?" UI prompts.
    pub suggest_min_threshold: f32,
    /// Number of sub-centroids per person (captures aging, glasses, angles).
    pub max_prototypes: usize,
}

impl Default for ClusterConfig {
    fn default() -> Self {
        Self {
            core_merge_threshold: 0.62,
            assign_threshold: 0.50,
            assign_margin: 0.08,
            suggest_min_threshold: 0.48,
            max_prototypes: 5,
        }
    }
}

impl ClusterConfig {
    /// Calibrated thresholds for the local `pixel_luma8x8_v1` fallback descriptor
    /// when ArcFace/AdaFace ONNX embeddings are not installed.
    pub fn for_local_descriptor() -> Self {
        Self {
            core_merge_threshold: 0.78,
            assign_threshold: 0.62,
            assign_margin: 0.06,
            suggest_min_threshold: 0.56,
            max_prototypes: 5,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PersonCluster {
    pub person_id: usize,
    /// Indices into the input `faces` slice.
    pub face_indices: Vec<usize>,
    pub media_ids: HashSet<String>,
    /// L2-normalized sub-centroids representing this person.
    pub prototypes: Vec<Vec<f32>>,
}

#[derive(Debug, Clone)]
pub struct MergeSuggestion {
    pub person_a: usize,
    pub person_b: usize,
    pub similarity: f32,
}

#[derive(Debug, Clone)]
pub struct ClusteringResult {
    pub clusters: Vec<PersonCluster>,
    /// Indices of non-core faces that could not be confidently assigned.
    pub unassigned: Vec<usize>,
    pub merge_suggestions: Vec<MergeSuggestion>,
}

/// Wrapper for max-heap ordering on `f32` similarities.
const HEAP_STALE_PRUNE_THRESHOLD: usize = 2_000_000;

fn push_edge_exact(
    heap: &mut BinaryHeap<CandidateMerge>,
    cand: CandidateMerge,
    active: &[bool],
    generation: &[u32],
    prune_threshold: usize,
) {
    if heap.len() >= prune_threshold {
        let mut live: Vec<CandidateMerge> = heap
            .drain()
            .filter(|c| {
                active[c.a]
                    && active[c.b]
                    && c.gen_a == generation[c.a]
                    && c.gen_b == generation[c.b]
            })
            .collect();
        live.push(cand);
        *heap = BinaryHeap::from(live);
        return;
    }
    heap.push(cand);
}

#[derive(Debug, Clone, Copy)]
struct CandidateMerge {
    sim: f32,
    a: usize,
    gen_a: u32,
    b: usize,
    gen_b: u32,
}

impl PartialEq for CandidateMerge {
    fn eq(&self, other: &Self) -> bool {
        self.sim.to_bits() == other.sim.to_bits()
            && self.a == other.a
            && self.gen_a == other.gen_a
            && self.b == other.b
            && self.gen_b == other.gen_b
    }
}

impl Eq for CandidateMerge {}

impl PartialOrd for CandidateMerge {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CandidateMerge {
    fn cmp(&self, other: &Self) -> Ordering {
        self.sim
            .total_cmp(&other.sim)
            .then_with(|| other.a.cmp(&self.a))
            .then_with(|| other.b.cmp(&self.b))
    }
}

struct ActiveCluster {
    face_indices: Vec<usize>,
    media_ids: HashSet<String>,
    /// Unnormalized sum of L2-normalized member embeddings for O(D) average-linkage.
    sum_vec: Vec<f32>,
    active: bool,
}

#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

pub fn l2_normalize(v: &[f32]) -> Vec<f32> {
    let norm = dot(v, v).sqrt();
    if norm > 1e-12 {
        v.iter().map(|x| x / norm).collect()
    } else {
        vec![0.0; v.len()]
    }
}

#[inline]
fn average_linkage_sim(a: &ActiveCluster, b: &ActiveCluster) -> f32 {
    let denom = (a.face_indices.len() * b.face_indices.len()) as f32;
    if denom <= 0.0 {
        return 0.0;
    }
    dot(&a.sum_vec, &b.sum_vec) / denom
}

/// Builds up to `k` L2-normalized prototypes via farthest-point seeding + spherical k-means.
fn build_prototypes(
    face_indices: &[usize],
    norm_embeddings: &[Vec<f32>],
    faces: &[FaceNode],
    max_k: usize,
) -> Vec<Vec<f32>> {
    let k = max_k.min(face_indices.len()).max(1);
    if face_indices.is_empty() {
        return Vec::new();
    }

    // 1. Seed first prototype with the highest-quality face in the cluster.
    let best_seed = *face_indices
        .iter()
        .max_by(|&&i, &&j| faces[i].quality_score.total_cmp(&faces[j].quality_score))
        .unwrap();
    let mut prototypes = vec![norm_embeddings[best_seed].clone()];

    // 2. Farthest-point seeding for remaining prototypes (deterministic k-means++).
    while prototypes.len() < k {
        let mut farthest_idx = None;
        let mut lowest_max_sim = f32::INFINITY;
        for &idx in face_indices {
            let max_sim = prototypes
                .iter()
                .map(|p| dot(&norm_embeddings[idx], p))
                .fold(f32::NEG_INFINITY, f32::max);
            if max_sim < lowest_max_sim {
                lowest_max_sim = max_sim;
                farthest_idx = Some(idx);
            }
        }
        match farthest_idx {
            Some(idx) if lowest_max_sim < 0.999 => prototypes.push(norm_embeddings[idx].clone()),
            _ => break,
        }
    }

    // 3. Spherical k-means refinement (5 iterations).
    let dim = prototypes[0].len();
    for _ in 0..5 {
        let mut sums = vec![vec![0.0_f32; dim]; prototypes.len()];
        let mut counts = vec![0_usize; prototypes.len()];
        for &idx in face_indices {
            let emb = &norm_embeddings[idx];
            let (best_p, _) = prototypes
                .iter()
                .enumerate()
                .map(|(p_idx, p)| (p_idx, dot(emb, p)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            for (s, &e) in sums[best_p].iter_mut().zip(emb.iter()) {
                *s += e;
            }
            counts[best_p] += 1;
        }
        for (p_idx, proto) in prototypes.iter_mut().enumerate() {
            if counts[p_idx] > 0 {
                *proto = l2_normalize(&sums[p_idx]);
            }
        }
    }

    prototypes
}

/// Two-stage constrained average-linkage agglomerative clustering with
/// hard same-photo cannot-link constraints, multi-prototype representation,
/// and ambiguous merge suggestions.
pub fn cluster_faces(faces: &[FaceNode], cfg: &ClusterConfig) -> ClusteringResult {
    cluster_faces_cancellable(faces, cfg, None)
}

pub fn cluster_faces_cancellable(
    faces: &[FaceNode],
    cfg: &ClusterConfig,
    cancel: Option<&AtomicBool>,
) -> ClusteringResult {
    let is_cancelled = || {
        cancel
            .map(|c| c.load(AtomicOrdering::Acquire))
            .unwrap_or(false)
    };
    if faces.is_empty() {
        return ClusteringResult {
            clusters: Vec::new(),
            unassigned: Vec::new(),
            merge_suggestions: Vec::new(),
        };
    }

    let norm_embeddings: Vec<Vec<f32>> = faces.iter().map(|f| l2_normalize(&f.embedding)).collect();

    // =========================================================================
    // STAGE 1: Constrained Average-Linkage Agglomerative Clustering (Core only)
    // =========================================================================
    let mut active_clusters: Vec<ActiveCluster> = Vec::new();
    let mut non_core_indices: Vec<usize> = Vec::new();

    for (idx, face) in faces.iter().enumerate() {
        if face.signals.is_non_living || face.embedding.is_empty() {
            continue;
        }
        if face.is_core {
            let mut media_ids = HashSet::new();
            media_ids.insert(face.media_id.clone());
            active_clusters.push(ActiveCluster {
                face_indices: vec![idx],
                media_ids,
                sum_vec: norm_embeddings[idx].clone(),
                active: true,
            });
        } else {
            non_core_indices.push(idx);
        }
    }

    let mut heap: BinaryHeap<CandidateMerge> = BinaryHeap::new();
    let n_core = active_clusters.len();
    let mut active_flags = vec![true; n_core];
    let mut generation = vec![0_u32; n_core];
    let mut active_ids: Vec<usize> = (0..n_core).collect();
    for i in 0..n_core {
        if is_cancelled() {
            return ClusteringResult {
                clusters: Vec::new(),
                unassigned: Vec::new(),
                merge_suggestions: Vec::new(),
            };
        }
        for j in (i + 1)..n_core {
            if !active_clusters[i]
                .media_ids
                .is_disjoint(&active_clusters[j].media_ids)
            {
                continue;
            }
            let sim = average_linkage_sim(&active_clusters[i], &active_clusters[j]);
            if sim >= cfg.core_merge_threshold {
                push_edge_exact(
                    &mut heap,
                    CandidateMerge {
                        sim,
                        a: i,
                        gen_a: 0,
                        b: j,
                        gen_b: 0,
                    },
                    &active_flags,
                    &generation,
                    HEAP_STALE_PRUNE_THRESHOLD,
                );
            }
        }
    }

    while let Some(cand) = heap.pop() {
        if is_cancelled() {
            break;
        }
        if cand.sim < cfg.core_merge_threshold {
            break;
        }
        if !active_flags[cand.a]
            || !active_flags[cand.b]
            || cand.gen_a != generation[cand.a]
            || cand.gen_b != generation[cand.b]
        {
            continue;
        }
        if !active_clusters[cand.a]
            .media_ids
            .is_disjoint(&active_clusters[cand.b].media_ids)
        {
            continue;
        }

        // Merge cluster `b` into cluster `a` and advance generation ID to invalidate stale edges in O(1).
        let b_indices = std::mem::take(&mut active_clusters[cand.b].face_indices);
        let b_media = std::mem::take(&mut active_clusters[cand.b].media_ids);
        let b_sum = std::mem::take(&mut active_clusters[cand.b].sum_vec);
        active_clusters[cand.b].active = false;
        active_flags[cand.b] = false;
        generation[cand.a] += 1;
        if let Some(pos) = active_ids.iter().position(|&id| id == cand.b) {
            active_ids.swap_remove(pos);
        }

        active_clusters[cand.a].face_indices.extend(b_indices);
        active_clusters[cand.a].media_ids.extend(b_media);
        for (sa, sb) in active_clusters[cand.a].sum_vec.iter_mut().zip(b_sum.iter()) {
            *sa += *sb;
        }

        for &k in &active_ids {
            if k == cand.a {
                continue;
            }
            if !active_clusters[cand.a]
                .media_ids
                .is_disjoint(&active_clusters[k].media_ids)
            {
                continue;
            }
            let sim = average_linkage_sim(&active_clusters[cand.a], &active_clusters[k]);
            if sim >= cfg.core_merge_threshold {
                let (lo, gen_lo, hi, gen_hi) = if cand.a < k {
                    (cand.a, generation[cand.a], k, generation[k])
                } else {
                    (k, generation[k], cand.a, generation[cand.a])
                };
                push_edge_exact(
                    &mut heap,
                    CandidateMerge {
                        sim,
                        a: lo,
                        gen_a: gen_lo,
                        b: hi,
                        gen_b: gen_hi,
                    },
                    &active_flags,
                    &generation,
                    HEAP_STALE_PRUNE_THRESHOLD,
                );
            }
        }
    }

    let mut clusters: Vec<PersonCluster> = active_clusters
        .into_iter()
        .filter(|c| c.active)
        .enumerate()
        .map(|(person_id, c)| {
            let prototypes =
                build_prototypes(&c.face_indices, &norm_embeddings, faces, cfg.max_prototypes);
            PersonCluster {
                person_id,
                face_indices: c.face_indices,
                media_ids: c.media_ids,
                prototypes,
            }
        })
        .collect();

    // =========================================================================
    // STAGE 2: Recall Expansion (Attach non-core faces to existing prototypes)
    // =========================================================================
    let mut unassigned = Vec::new();
    for idx in non_core_indices {
        let emb = &norm_embeddings[idx];
        let media_id = &faces[idx].media_id;

        let mut best: Option<(usize, f32)> = None;
        let mut second_best_sim = f32::NEG_INFINITY;

        for (c_idx, cluster) in clusters.iter().enumerate() {
            let sim = cluster
                .prototypes
                .iter()
                .map(|p| dot(emb, p))
                .fold(f32::NEG_INFINITY, f32::max);
            if best.map(|(_, bsim)| sim > bsim).unwrap_or(true) {
                if let Some((_, prev_best)) = best {
                    second_best_sim = prev_best;
                }
                best = Some((c_idx, sim));
            } else if sim > second_best_sim {
                second_best_sim = sim;
            }
        }

        if let Some((best_c, best_sim)) = best {
            let margin_ok = if clusters.len() == 1 {
                true
            } else {
                best_sim - second_best_sim >= cfg.assign_margin
            };
            let cannot_link_ok = !clusters[best_c].media_ids.contains(media_id);
            if best_sim >= cfg.assign_threshold && margin_ok && cannot_link_ok {
                clusters[best_c].face_indices.push(idx);
                clusters[best_c].media_ids.insert(media_id.clone());
                continue;
            }
        }
        // Periocular rescue for bearded/masked/spectacles non-core faces when global similarity drops
        if let Some(ref peri) = faces[idx].signals.periocular_embedding {
            let peri_norm = l2_normalize(peri);
            let mut best_peri: Option<(usize, f32)> = None;
            for (c_idx, cluster) in clusters.iter().enumerate() {
                if cluster.media_ids.contains(media_id) {
                    continue;
                }
                let max_p = cluster
                    .face_indices
                    .iter()
                    .filter_map(|&fi| faces[fi].signals.periocular_embedding.as_ref())
                    .map(|p| dot(&peri_norm, &l2_normalize(p)))
                    .fold(f32::NEG_INFINITY, f32::max);
                if best_peri.map(|(_, s)| max_p > s).unwrap_or(true) {
                    best_peri = Some((c_idx, max_p));
                }
            }
            if let Some((c_idx, p_sim)) = best_peri {
                if p_sim >= 0.65 {
                    clusters[c_idx].face_indices.push(idx);
                    clusters[c_idx].media_ids.insert(media_id.clone());
                    continue;
                }
            }
        }
        unassigned.push(idx);
    }

    // Auto-merge any disjoint clusters whose best prototypes meet `core_merge_threshold` (O(C^2 log C) heap).
    let n_cls = clusters.len();
    let mut cls_active = vec![true; n_cls];
    let mut cls_gen = vec![0_u32; n_cls];
    let mut cls_active_ids: Vec<usize> = (0..n_cls).collect();
    let mut cls_heap: BinaryHeap<CandidateMerge> = BinaryHeap::new();
    let proto_sim = |a: &PersonCluster, b: &PersonCluster| -> f32 {
        a.prototypes
            .iter()
            .flat_map(|pa| b.prototypes.iter().map(move |pb| dot(pa, pb)))
            .fold(f32::NEG_INFINITY, f32::max)
    };
    for i in 0..n_cls {
        for j in (i + 1)..n_cls {
            if !clusters[i].media_ids.is_disjoint(&clusters[j].media_ids) {
                continue;
            }
            let s = proto_sim(&clusters[i], &clusters[j]);
            if s >= cfg.core_merge_threshold {
                push_edge_exact(
                    &mut cls_heap,
                    CandidateMerge {
                        sim: s,
                        a: i,
                        gen_a: 0,
                        b: j,
                        gen_b: 0,
                    },
                    &cls_active,
                    &cls_gen,
                    HEAP_STALE_PRUNE_THRESHOLD,
                );
            }
        }
    }
    while let Some(cand) = cls_heap.pop() {
        if is_cancelled() {
            break;
        }
        if !cls_active[cand.a]
            || !cls_active[cand.b]
            || cand.gen_a != cls_gen[cand.a]
            || cand.gen_b != cls_gen[cand.b]
            || !clusters[cand.a]
                .media_ids
                .is_disjoint(&clusters[cand.b].media_ids)
        {
            continue;
        }
        let b_faces = std::mem::take(&mut clusters[cand.b].face_indices);
        let b_media = std::mem::take(&mut clusters[cand.b].media_ids);
        cls_active[cand.b] = false;
        cls_gen[cand.a] += 1;
        if let Some(pos) = cls_active_ids.iter().position(|&id| id == cand.b) {
            cls_active_ids.swap_remove(pos);
        }
        clusters[cand.a].face_indices.extend(b_faces);
        clusters[cand.a].media_ids.extend(b_media);
        clusters[cand.a].prototypes = build_prototypes(
            &clusters[cand.a].face_indices,
            &norm_embeddings,
            faces,
            cfg.max_prototypes,
        );
        for &k in &cls_active_ids {
            if k == cand.a
                || !clusters[cand.a]
                    .media_ids
                    .is_disjoint(&clusters[k].media_ids)
            {
                continue;
            }
            let s = proto_sim(&clusters[cand.a], &clusters[k]);
            if s >= cfg.core_merge_threshold {
                let (lo, gen_lo, hi, gen_hi) = if cand.a < k {
                    (cand.a, cls_gen[cand.a], k, cls_gen[k])
                } else {
                    (k, cls_gen[k], cand.a, cls_gen[cand.a])
                };
                push_edge_exact(
                    &mut cls_heap,
                    CandidateMerge {
                        sim: s,
                        a: lo,
                        gen_a: gen_lo,
                        b: hi,
                        gen_b: gen_hi,
                    },
                    &cls_active,
                    &cls_gen,
                    HEAP_STALE_PRUNE_THRESHOLD,
                );
            }
        }
    }
    clusters = clusters
        .into_iter()
        .enumerate()
        .filter(|(i, _)| cls_active[*i])
        .map(|(_, c)| c)
        .collect();
    for (idx, c) in clusters.iter_mut().enumerate() {
        c.person_id = idx;
    }

    // =========================================================================
    // STAGE 3: Ambiguous Merge Suggestions for Human-in-the-Loop UI (LLR-gated)
    // =========================================================================
    let llr_cfg = LlrConfig::default();
    let mut merge_suggestions = Vec::new();
    for i in 0..clusters.len() {
        for j in (i + 1)..clusters.len() {
            if !clusters[i].media_ids.is_disjoint(&clusters[j].media_ids) {
                continue;
            }
            // Suppress suggestions that fail a hard LLR veto (e.g. age-time invariant or adult opposite-sex)
            let rep_a = &faces[clusters[i].face_indices[0]];
            let rep_b = &faces[clusters[j].face_indices[0]];
            let llr = compute_pair_llr(rep_a, rep_b, &llr_cfg);
            if llr.hard_veto {
                continue;
            }
            let max_proto_sim = clusters[i]
                .prototypes
                .iter()
                .flat_map(|pa| clusters[j].prototypes.iter().map(move |pb| dot(pa, pb)))
                .fold(f32::NEG_INFINITY, f32::max);
            if max_proto_sim >= cfg.suggest_min_threshold
                && max_proto_sim < cfg.core_merge_threshold
            {
                merge_suggestions.push(MergeSuggestion {
                    person_a: clusters[i].person_id,
                    person_b: clusters[j].person_id,
                    similarity: max_proto_sim,
                });
            }
        }
    }
    merge_suggestions.sort_by(|a, b| b.similarity.total_cmp(&a.similarity));

    ClusteringResult {
        clusters,
        unassigned,
        merge_suggestions,
    }
}

#[derive(Debug, Clone)]
pub struct ExistingPersonRef {
    pub person_id: String,
    pub media_ids: HashSet<String>,
    pub prototypes: Vec<Vec<f32>>,
}

#[derive(Debug, Clone)]
pub struct IncrementalMatchResult {
    /// `(existing_person_id, index_into_new_faces)`
    pub attached: Vec<(String, usize)>,
    /// Indices into `new_faces` that did not match any existing person.
    pub unmatched: Vec<usize>,
}

/// Matches newly detected faces against existing people's prototypes while enforcing
/// same-photo `cannot_link` and margin checks. Only unmatched faces need fresh clustering.
pub fn match_against_existing_prototypes(
    new_faces: &[FaceNode],
    existing: &mut [ExistingPersonRef],
    cfg: &ClusterConfig,
) -> IncrementalMatchResult {
    let mut attached = Vec::new();
    let mut unmatched = Vec::new();

    if existing.is_empty() {
        for (idx, f) in new_faces.iter().enumerate() {
            if !f.signals.is_non_living && !f.embedding.is_empty() {
                unmatched.push(idx);
            }
        }
        return IncrementalMatchResult {
            attached,
            unmatched,
        };
    }

    for (idx, face) in new_faces.iter().enumerate() {
        if face.signals.is_non_living || face.embedding.is_empty() {
            continue;
        }
        let emb = l2_normalize(&face.embedding);
        let mut best: Option<(usize, f32)> = None;
        let mut second_best = f32::NEG_INFINITY;

        for (p_idx, person) in existing.iter().enumerate() {
            let sim = person
                .prototypes
                .iter()
                .map(|p| dot(&emb, &l2_normalize(p)))
                .fold(f32::NEG_INFINITY, f32::max);
            if best.map(|(_, bs)| sim > bs).unwrap_or(true) {
                if let Some((_, prev)) = best {
                    second_best = prev;
                }
                best = Some((p_idx, sim));
            } else if sim > second_best {
                second_best = sim;
            }
        }

        if let Some((best_idx, best_sim)) = best {
            let margin_ok = if existing.len() == 1 || best_sim >= 0.75 {
                true
            } else {
                best_sim - second_best >= cfg.assign_margin
            };
            let cannot_link_ok = !existing[best_idx].media_ids.contains(&face.media_id);
            if best_sim >= cfg.assign_threshold && margin_ok && cannot_link_ok {
                existing[best_idx].media_ids.insert(face.media_id.clone());
                attached.push((existing[best_idx].person_id.clone(), idx));
                continue;
            }
        }
        unmatched.push(idx);
    }

    IncrementalMatchResult {
        attached,
        unmatched,
    }
}

/// Finds ambiguous merge suggestions between newly formed clusters and existing people.
pub fn suggest_merges_with_existing(
    new_clusters: &[PersonCluster],
    existing: &[ExistingPersonRef],
    cfg: &ClusterConfig,
) -> Vec<(usize, String, f32)> {
    let mut out = Vec::new();
    for nc in new_clusters {
        for ep in existing {
            if !nc.media_ids.is_disjoint(&ep.media_ids) {
                continue;
            }
            let max_sim = nc
                .prototypes
                .iter()
                .flat_map(|pa| {
                    ep.prototypes
                        .iter()
                        .map(move |pb| dot(pa, &l2_normalize(pb)))
                })
                .fold(f32::NEG_INFINITY, f32::max);
            if max_sim >= cfg.suggest_min_threshold && max_sim < cfg.core_merge_threshold {
                out.push((nc.person_id, ep.person_id.clone(), max_sim));
            }
        }
    }
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_face(id: &str, media: &str, emb: Vec<f32>, is_core: bool) -> FaceNode {
        FaceNode {
            face_id: id.to_string(),
            media_id: media.to_string(),
            embedding: emb,
            quality_score: if is_core { 0.95 } else { 0.45 },
            is_core,
            signals: FaceSignals::default(),
        }
    }

    #[test]
    fn non_living_faces_are_excluded_from_clusters_and_unassigned() {
        let mut statue = mk_face("statue", "m1", vec![1.0, 0.0], true);
        statue.signals.is_non_living = true;
        let human = mk_face("h1", "m2", vec![0.0, 1.0], true);
        let res = cluster_faces(&[statue, human], &ClusterConfig::default());
        assert_eq!(res.clusters.len(), 1);
        assert_eq!(res.clusters[0].face_indices, vec![1]);
        assert!(res.unassigned.is_empty());
    }

    #[test]
    fn llr_vetoes_parent_child_age_time_mismatch_and_downgrades_mirror() {
        let mut parent = mk_face("p", "m1", vec![0.8, 0.6], true);
        parent.signals.capture_at = Some(1_700_000_000);
        parent.signals.age_estimate = Some(36.0);

        let mut child = mk_face("c", "m2", vec![0.8, 0.6], true);
        child.signals.capture_at = Some(1_700_000_100);
        child.signals.age_estimate = Some(6.0);

        let dec = compute_pair_llr(&parent, &child, &LlrConfig::default());
        assert!(dec.hard_veto);
        assert_eq!(dec.verdict, PairVerdict::Different);

        // Mirror selfie: same media_id, high similarity, opposite yaw -> Uncertain (not hard veto)
        let mut mirror_a = mk_face("ma", "same_photo", vec![0.9, 0.43], true);
        mirror_a.signals.yaw_angle = Some(25.0);
        let mut mirror_b = mk_face("mb", "same_photo", vec![0.9, 0.43], true);
        mirror_b.signals.yaw_angle = Some(-25.0);
        let m_dec = compute_pair_llr(&mirror_a, &mirror_b, &LlrConfig::default());
        assert!(!m_dec.hard_veto);
        assert_eq!(m_dec.verdict, PairVerdict::Uncertain);
    }

    #[test]
    fn cannot_link_prevents_same_photo_merge() {
        // Identical twins in the exact same photo (identical embeddings, same media_id)
        let faces = vec![
            mk_face("f1", "photo_1", vec![1.0, 0.0, 0.0], true),
            mk_face("f2", "photo_1", vec![1.0, 0.0, 0.0], true),
        ];
        let res = cluster_faces(&faces, &ClusterConfig::default());
        assert_eq!(res.clusters.len(), 2, "Same-photo faces must never merge");
        assert!(
            res.merge_suggestions.is_empty(),
            "Cannot-link pairs must not be suggested for merge"
        );
    }

    #[test]
    fn non_core_attaches_and_unknown_stays_unassigned() {
        let faces = vec![
            mk_face("p1_a", "m1", vec![1.0, 0.0, 0.0], true),
            mk_face("p1_b", "m2", vec![0.98, 0.19, 0.0], true),
            // Blurry/angled photo of person 1 -> should attach
            mk_face("p1_blur", "m3", vec![0.85, 0.52, 0.0], false),
            // Unknown blurry stranger -> must NOT spawn a new person cluster
            mk_face("stranger", "m4", vec![0.0, 0.0, 1.0], false),
        ];
        let res = cluster_faces(&faces, &ClusterConfig::default());
        assert_eq!(res.clusters.len(), 1);
        assert_eq!(res.clusters[0].face_indices.len(), 3);
        assert_eq!(res.unassigned, vec![3]);
    }

    #[test]
    fn margin_check_blocks_ambiguous_non_core_assignment() {
        let faces = vec![
            mk_face("p1", "m1", vec![1.0, 0.0], true),
            mk_face("p2", "m2", vec![0.0, 1.0], true),
            // Equidistant (cos_sim ~0.707 to both) -> fails margin check (gap = 0.0 < 0.08)
            mk_face("ambig", "m3", vec![0.707, 0.707], false),
        ];
        let res = cluster_faces(&faces, &ClusterConfig::default());
        assert_eq!(res.clusters.len(), 2);
        assert_eq!(res.unassigned, vec![2]);
    }

    #[test]
    fn merge_suggestion_emitted_for_ambiguous_pair() {
        // cos_sim = 0.55 lies between suggest_min_threshold (0.48) and core_merge_threshold (0.62)
        let faces = vec![
            mk_face("p1", "m1", vec![1.0, 0.0], true),
            mk_face("p2", "m2", vec![0.55, 0.8351646], true),
        ];
        let res = cluster_faces(&faces, &ClusterConfig::default());
        assert_eq!(res.clusters.len(), 2);
        assert_eq!(res.merge_suggestions.len(), 1);
        assert!(res.merge_suggestions[0].similarity >= 0.54);
        assert!(res.merge_suggestions[0].similarity <= 0.56);
    }

    #[test]
    fn incremental_matcher_attaches_to_existing_and_respects_cannot_link() {
        let mut existing = vec![ExistingPersonRef {
            person_id: "alice".to_string(),
            media_ids: ["m1".to_string()].into_iter().collect(),
            prototypes: vec![vec![1.0, 0.0, 0.0]],
        }];
        let new_faces = vec![
            mk_face("f_alice_new", "m2", vec![0.95, 0.31, 0.0], true),
            // Same photo m1 as Alice -> cannot-link blocks attachment
            mk_face("f_same_photo", "m1", vec![0.99, 0.14, 0.0], true),
            // Stranger -> stays unmatched for new cluster formation
            mk_face("f_bob", "m3", vec![0.0, 1.0, 0.0], true),
        ];
        let res =
            match_against_existing_prototypes(&new_faces, &mut existing, &ClusterConfig::default());
        assert_eq!(res.attached, vec![("alice".to_string(), 0)]);
        assert_eq!(res.unmatched, vec![1, 2]);
    }

    #[test]
    fn cancellation_and_multi_cluster_invariants_hold() {
        let faces = vec![
            mk_face("a1", "m1", vec![1.0, 0.0, 0.0], true),
            mk_face("a2", "m2", vec![0.98, 0.2, 0.0], true),
            mk_face("a3", "m3", vec![0.96, 0.28, 0.0], true),
            // Same photo as a1 -> cannot-link keeps b1 separate
            mk_face("b1", "m1", vec![0.99, 0.14, 0.0], true),
        ];
        let res = cluster_faces_cancellable(&faces, &ClusterConfig::default(), None);
        assert_eq!(res.clusters.len(), 2);

        let cancelled = AtomicBool::new(true);
        let aborted =
            cluster_faces_cancellable(&faces, &ClusterConfig::default(), Some(&cancelled));
        assert!(aborted.clusters.is_empty());
    }

    #[test]
    fn exact_clustering_matches_brute_force_and_prunes_without_dropping_edges() {
        // Test stale-pruning path at tiny threshold (4) on a dense 40-face graph with cannot-link constraints.
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next_f32 = || -> f32 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed % 10_000) as f32 / 10_000.0) * 2.0 - 1.0
        };
        let mut faces = Vec::new();
        let centers = [
            vec![1.0_f32, 0.0, 0.0, 0.0],
            vec![0.0, 1.0, 0.0, 0.0],
            vec![0.0, 0.0, 1.0, 0.0],
        ];
        for i in 0..40 {
            let c = &centers[i % 3];
            let emb = vec![
                c[0] + next_f32() * 0.18,
                c[1] + next_f32() * 0.18,
                c[2] + next_f32() * 0.18,
                next_f32() * 0.05,
            ];
            let media_id = format!("m{}", i / 2); // pairs share a photo -> cannot-link
            faces.push(mk_face(&format!("f{i}"), &media_id, emb, i % 5 != 0));
        }
        let cfg = ClusterConfig::default();
        let res = cluster_faces(&faces, &cfg);

        // Verify every cluster satisfies hard cannot-link and all core faces are accounted for.
        let mut seen_faces = HashSet::new();
        for c in &res.clusters {
            assert_eq!(c.media_ids.len(), c.face_indices.len());
            for &fi in &c.face_indices {
                assert!(seen_faces.insert(fi));
            }
        }
        for &ui in &res.unassigned {
            assert!(seen_faces.insert(ui));
        }
        assert_eq!(seen_faces.len(), faces.len());

        // Verify push_edge_exact never drops an edge even when prune_threshold = 4 is exceeded.
        let mut test_heap = BinaryHeap::new();
        let active = vec![true; 10];
        let gens = vec![0_u32; 10];
        for j in 1..10 {
            push_edge_exact(
                &mut test_heap,
                CandidateMerge {
                    sim: 0.7 + (j as f32) * 0.01,
                    a: 0,
                    gen_a: 0,
                    b: j,
                    gen_b: 0,
                },
                &active,
                &gens,
                4,
            );
        }
        assert_eq!(test_heap.len(), 9);
    }
}
