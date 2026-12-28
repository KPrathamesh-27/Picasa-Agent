use image::imageops::FilterType;
pub use photoagent_filesystem::sha256_file;
use serde::Serialize;
use std::{collections::HashMap, path::Path};

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateGroupResult {
    pub id: String,
    pub kind: String, // "exact" | "similar"
    pub media_ids: Vec<String>,
}

/// Computes a 64-bit difference hash (dHash) from an already-decoded `RgbImage` (zero re-decode).
pub fn compute_dhash_rgb(rgb: &image::RgbImage) -> u64 {
    let small = image::imageops::resize(rgb, 9, 8, FilterType::Triangle);
    let luma = |x: u32, y: u32| -> u32 {
        let p = small.get_pixel(x, y).0;
        (77 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2])) >> 8
    };
    let mut hash = 0u64;
    let mut bit = 0u32;
    for y in 0..8 {
        for x in 0..8 {
            if luma(x, y) > luma(x + 1, y) {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    hash
}

/// Computes a 64-bit difference hash (dHash) using Windows WIC scaled decode (or `zune-jpeg` fallback).
pub fn compute_dhash(path: &Path) -> Option<u64> {
    let bytes = std::fs::read(path).ok()?;
    let rgb = if let Some(wic) = photoagent_metadata::try_decode_wic_small(&bytes, 256) {
        wic
    } else if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut dec = zune_jpeg::JpegDecoder::new(bytes.as_slice());
        dec.decode_headers().ok()?;
        let px = dec.decode().ok()?;
        let (w, h) = dec.dimensions()?;
        image::RgbImage::from_raw(w as u32, h as u32, px)?
    } else {
        image::load_from_memory(&bytes).ok()?.to_rgb8()
    };
    Some(compute_dhash_rgb(&rgb))
}

/// 4x16-bit Multi-Index Hashing (MIH) index for O(1)-bucket single-image and all-pairs lookup (dist <= 7).
pub struct MihIndex {
    bands: [HashMap<u16, Vec<usize>>; 4],
    hashes: Vec<u64>,
}

impl MihIndex {
    pub fn build(hashes: Vec<u64>) -> Self {
        let mut bands: [HashMap<u16, Vec<usize>>; 4] = Default::default();
        for (idx, &h) in hashes.iter().enumerate() {
            for (b, table) in bands.iter_mut().enumerate() {
                table
                    .entry(((h >> (b * 16)) & 0xFFFF) as u16)
                    .or_default()
                    .push(idx);
            }
        }
        Self { bands, hashes }
    }

    pub fn query(&self, dhash: u64, max_hamming_dist: u32) -> Vec<usize> {
        let mut cands = Vec::new();
        for (b, table) in self.bands.iter().enumerate() {
            let key = ((dhash >> (b * 16)) & 0xFFFF) as u16;
            if let Some(list) = table.get(&key) {
                cands.extend_from_slice(list);
            }
            if max_hamming_dist >= 4 {
                for bit in 0..16 {
                    if let Some(list) = table.get(&(key ^ (1u16 << bit))) {
                        cands.extend_from_slice(list);
                    }
                }
            }
        }
        cands.sort_unstable();
        cands.dedup();
        cands
            .into_iter()
            .filter(|&j| hamming_distance(dhash, self.hashes[j]) <= max_hamming_dist)
            .collect()
    }
}

pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Groups exact duplicates (matching SHA-256) and visually similar images (dHash distance <= max_dist).
/// Uses 4x16-bit multi-index hashing when `max_hamming_dist <= 7` to avoid O(n^2) scans.
pub fn find_duplicate_groups(
    items: &[(String, Option<String>, Option<u64>)],
    max_hamming_dist: u32,
) -> Vec<DuplicateGroupResult> {
    let mut groups = Vec::new();

    // 1. Exact SHA-256 duplicates
    let mut by_sha: HashMap<&str, Vec<String>> = HashMap::new();
    for (id, sha, _) in items {
        if let Some(ref s) = sha {
            by_sha.entry(s.as_str()).or_default().push(id.clone());
        }
    }
    for (sha, ids) in by_sha {
        if ids.len() > 1 {
            groups.push(DuplicateGroupResult {
                id: format!("exact-{sha}"),
                kind: "exact".to_owned(),
                media_ids: ids,
            });
        }
    }

    // 2. Visually similar images by dHash
    let hashed: Vec<(&str, u64)> = items
        .iter()
        .filter_map(|(id, _, dhash)| dhash.map(|h| (id.as_str(), h)))
        .collect();
    let mut visited = vec![false; hashed.len()];

    if max_hamming_dist <= 7 {
        let mih = MihIndex::build(hashed.iter().map(|&(_, h)| h).collect());
        for i in 0..hashed.len() {
            if visited[i] {
                continue;
            }
            let (id_i, h_i) = hashed[i];
            visited[i] = true;
            let mut cluster = vec![id_i.to_owned()];
            for j in mih.query(h_i, max_hamming_dist) {
                if j > i && !visited[j] {
                    visited[j] = true;
                    cluster.push(hashed[j].0.to_owned());
                }
            }
            if cluster.len() > 1 {
                groups.push(DuplicateGroupResult {
                    id: format!("similar-{h_i:016x}"),
                    kind: "similar".to_owned(),
                    media_ids: cluster,
                });
            }
        }
    } else {
        for i in 0..hashed.len() {
            if visited[i] {
                continue;
            }
            let (id_i, h_i) = hashed[i];
            let mut cluster = vec![id_i.to_owned()];
            visited[i] = true;
            for j in (i + 1)..hashed.len() {
                if visited[j] {
                    continue;
                }
                if hamming_distance(h_i, hashed[j].1) <= max_hamming_dist {
                    visited[j] = true;
                    cluster.push(hashed[j].0.to_owned());
                }
            }
            if cluster.len() > 1 {
                groups.push(DuplicateGroupResult {
                    id: format!("similar-{h_i:016x}"),
                    kind: "similar".to_owned(),
                    media_ids: cluster,
                });
            }
        }
    }

    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_exact_and_visually_similar_images() {
        let dir = tempfile::tempdir().unwrap();
        let p1 = dir.path().join("a.png");
        let p2 = dir.path().join("b.png");
        let mut img1 = image::RgbImage::new(64, 64);
        for (x, y, px) in img1.enumerate_pixels_mut() {
            *px = image::Rgb([(x * 3) as u8, (y * 3) as u8, 128]);
        }
        img1.save(&p1).unwrap();
        // Slightly resized/re-saved copy
        image::DynamicImage::ImageRgb8(img1)
            .resize_exact(48, 48, FilterType::Triangle)
            .save(&p2)
            .unwrap();

        let h1 = compute_dhash(&p1).unwrap();
        let h2 = compute_dhash(&p2).unwrap();
        assert!(hamming_distance(h1, h2) <= 4);

        let groups = find_duplicate_groups(
            &[
                ("m1".into(), Some("abc".into()), Some(h1)),
                ("m2".into(), Some("abc".into()), Some(h2)),
                ("m3".into(), Some("def".into()), Some(0xFFFF_0000_FFFF_0000)),
            ],
            6,
        );
        assert!(groups
            .iter()
            .any(|g| g.kind == "exact" && g.media_ids.len() == 2));
        assert!(groups
            .iter()
            .any(|g| g.kind == "similar" && g.media_ids.len() == 2));
    }

    #[test]
    fn multi_index_hashing_finds_distance_6_across_bands() {
        // 6 bits flipped across all 4 bands (2+2+1+1 = 6): bands 2 and 3 have 1 bit diff each.
        let h1 = 0x0000_0000_0000_0000u64;
        let h2 = (0b11u64) | (0b11u64 << 16) | (0b1u64 << 32) | (0b1u64 << 48);
        assert_eq!(hamming_distance(h1, h2), 6);
        let groups = find_duplicate_groups(
            &[
                ("a".into(), None, Some(h1)),
                ("b".into(), None, Some(h2)),
                ("c".into(), None, Some(0xFFFF_FFFF_FFFF_FFFFu64)),
            ],
            6,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].media_ids, vec!["a", "b"]);

        let mih = MihIndex::build(vec![h1, h2, 0xFFFF_FFFF_FFFF_FFFFu64]);
        assert_eq!(mih.query(h1, 6), vec![0, 1]);
    }
}
