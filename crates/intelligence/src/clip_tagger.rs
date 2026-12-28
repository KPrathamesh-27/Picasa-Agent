use crate::l2_normalize;
use image::{imageops::FilterType, RgbImage};
use ort::{environment::Environment, session::Session, value::Tensor};
use std::{collections::HashMap, path::Path};

const CLIP_SIZE: u32 = 224;
const CLIP_CONTEXT_LEN: usize = 77;
const CLIP_BOS: i64 = 49406;
const CLIP_EOS: i64 = 49407;
const CLIP_MEAN: [f32; 3] = [0.48145466, 0.4578275, 0.40821073];
const CLIP_STD: [f32; 3] = [0.26862954, 0.26130258, 0.27577711];

pub const CLIP_CATEGORIES: &[(&str, &str)] = &[
    ("Family", "a photo of a family together"),
    ("People", "a portrait photo of a person or friends"),
    (
        "Celebrations",
        "a birthday party, wedding, or festival celebration",
    ),
    (
        "Travel",
        "a travel vacation photo of landmarks, beaches, or sightseeing",
    ),
    (
        "Nature",
        "a landscape photo of nature, mountains, trees, sky, or water",
    ),
    ("Food", "a photo of food, a meal, dinner, or dessert"),
    (
        "Architecture",
        "a photo of buildings, streets, or city architecture",
    ),
    ("Pets", "a photo of a pet dog, cat, or animal"),
    (
        "Documents",
        "a photo of a printed document, book page, or form",
    ),
    ("Receipts", "a photo of a paper receipt, bill, or invoice"),
    (
        "Screenshots",
        "a computer or phone screen screenshot with user interface",
    ),
    (
        "Art",
        "a poster, painting, drawing, or cartoon illustration",
    ),
];

#[derive(Debug, Clone)]
pub struct ClipPrediction {
    pub primary_category: String,
    pub confidence: f64,
    pub tags: Vec<String>,
}

pub fn clip_models_present(dir: &Path) -> bool {
    let has_vision = dir.join("vision_model.onnx").is_file()
        || dir.join("vision_model_fp16.onnx").is_file()
        || dir.join("vision_model_quantized.onnx").is_file();
    has_vision
        && dir.join("text_model_quantized.onnx").is_file()
        && dir.join("vocab.json").is_file()
        && dir.join("merges.txt").is_file()
}

fn load_bpe_encoder(
    vocab_path: &Path,
    merges_path: &Path,
) -> Result<(HashMap<String, i64>, HashMap<(String, String), usize>), String> {
    let vocab_raw = std::fs::read_to_string(vocab_path)
        .map_err(|e| format!("Failed reading CLIP vocab: {e}"))?;
    let vocab: HashMap<String, i64> =
        serde_json::from_str(&vocab_raw).map_err(|e| format!("Failed parsing CLIP vocab: {e}"))?;
    let merges_raw = std::fs::read_to_string(merges_path)
        .map_err(|e| format!("Failed reading CLIP merges: {e}"))?;
    let mut ranks = HashMap::new();
    for (idx, line) in merges_raw.lines().skip(1).enumerate() {
        let mut parts = line.split_whitespace();
        if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
            ranks.insert((a.to_owned(), b.to_owned()), idx);
        }
    }
    Ok((vocab, ranks))
}

fn bpe_word(word: &str, ranks: &HashMap<(String, String), usize>) -> Vec<String> {
    let mut chars: Vec<String> = word.chars().map(|c| c.to_string()).collect();
    if let Some(last) = chars.last_mut() {
        last.push_str("</w>");
    } else {
        return Vec::new();
    }
    loop {
        if chars.len() < 2 {
            break;
        }
        let mut best_pair: Option<(usize, usize)> = None;
        for i in 0..(chars.len() - 1) {
            if let Some(&rank) = ranks.get(&(chars[i].clone(), chars[i + 1].clone())) {
                if best_pair.map(|(_, br)| rank < br).unwrap_or(true) {
                    best_pair = Some((i, rank));
                }
            }
        }
        let Some((merge_idx, _)) = best_pair else {
            break;
        };
        let merged = format!("{}{}", chars[merge_idx], chars[merge_idx + 1]);
        chars.splice(merge_idx..=merge_idx + 1, std::iter::once(merged));
    }
    chars
}

fn encode_clip_prompt(
    prompt: &str,
    vocab: &HashMap<String, i64>,
    ranks: &HashMap<(String, String), usize>,
) -> ([i64; CLIP_CONTEXT_LEN], [i64; CLIP_CONTEXT_LEN]) {
    let mut ids = [CLIP_EOS; CLIP_CONTEXT_LEN];
    let mut mask = [0_i64; CLIP_CONTEXT_LEN];
    ids[0] = CLIP_BOS;
    mask[0] = 1;
    let mut pos = 1usize;

    for raw_word in prompt.to_ascii_lowercase().split_whitespace() {
        let word: String = raw_word
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '\'')
            .collect();
        if word.is_empty() {
            continue;
        }
        for tok in bpe_word(&word, ranks) {
            if pos >= CLIP_CONTEXT_LEN - 1 {
                break;
            }
            if let Some(&id) = vocab.get(&tok) {
                ids[pos] = id;
                mask[pos] = 1;
                pos += 1;
            }
        }
    }
    if pos < CLIP_CONTEXT_LEN {
        ids[pos] = CLIP_EOS;
        mask[pos] = 1;
    }
    (ids, mask)
}

fn build_clip_vision_session(
    env: &Environment,
    dir: &Path,
) -> Result<(Session, &'static str), String> {
    let fp32 = dir.join("vision_model.onnx");
    if fp32.is_file() {
        let (sess, ep) = crate::gpu_pipeline::build_session_cascade(env, &fp32, None)?;
        return Ok((sess, ep.as_str()));
    }
    let fp16 = dir.join("vision_model_fp16.onnx");
    if fp16.is_file() {
        let (sess, ep) = crate::gpu_pipeline::build_session_cascade(env, &fp16, None)?;
        return Ok((sess, ep.as_str()));
    }
    // int8 quantized CLIP models use CPU integer kernels (DirectML crashes on ConvInteger/MatMulInteger).
    let sess =
        crate::gpu_pipeline::build_cpu_session(env, &dir.join("vision_model_quantized.onnx"))?;
    Ok((sess, "CPU-int8"))
}

pub struct ClipTagger {
    vision: Session,
    vision_input: String,
    is_directml: bool,
    category_embeds: Vec<(&'static str, Vec<f32>)>,
}

pub fn encode_text_prompts(dir: &Path, prompts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
    if prompts.is_empty() {
        return Ok(Vec::new());
    }
    let env = crate::shared_ort_env()?;
    let mut text =
        crate::gpu_pipeline::build_cpu_session(env, &dir.join("text_model_quantized.onnx"))?;
    let (vocab, ranks) = load_bpe_encoder(&dir.join("vocab.json"), &dir.join("merges.txt"))?;
    let n = prompts.len();
    let mut flat_ids = Vec::with_capacity(n * CLIP_CONTEXT_LEN);
    let mut flat_mask = Vec::with_capacity(n * CLIP_CONTEXT_LEN);
    for prompt in prompts {
        let (ids, mask) = encode_clip_prompt(prompt, &vocab, &ranks);
        flat_ids.extend_from_slice(&ids);
        flat_mask.extend_from_slice(&mask);
    }

    let ids_tensor = Tensor::from_array(([n, CLIP_CONTEXT_LEN], flat_ids))
        .map_err(|e| format!("CLIP text input_ids failed: {e}"))?;
    let mask_tensor = Tensor::from_array(([n, CLIP_CONTEXT_LEN], flat_mask))
        .map_err(|e| format!("CLIP text attention_mask failed: {e}"))?;

    let has_mask = text.inputs().iter().any(|i| i.name() == "attention_mask");
    let outputs = if has_mask {
        text.run(ort::inputs!["input_ids" => ids_tensor, "attention_mask" => mask_tensor])
    } else {
        text.run(ort::inputs!["input_ids" => ids_tensor])
    }
    .map_err(|e| format!("CLIP text inference failed: {e}"))?;

    let mut text_vecs: Option<Vec<f32>> = None;
    for (_, val) in outputs.iter() {
        if let Ok((shape, data)) = val.try_extract_tensor::<f32>() {
            if shape.len() == 2 && shape[0] as usize == n && shape[1] as usize == 512 {
                text_vecs = Some(data.to_vec());
                break;
            }
        }
    }
    let raw_vecs = text_vecs.ok_or_else(|| "CLIP text_embeds [N, 512] not found".to_owned())?;
    let mut out = Vec::with_capacity(n);
    for idx in 0..n {
        let slice = &raw_vecs[idx * 512..(idx + 1) * 512];
        out.push(l2_normalize(slice.to_vec()));
    }
    Ok(out)
}

pub fn encode_clip_query_text(dir: &Path, query: &str) -> Result<Vec<f32>, String> {
    if !clip_models_present(dir) {
        return Err(format!("Missing CLIP ViT-B/32 files in {}", dir.display()));
    }
    encode_text_prompts(dir, &[query])?
        .into_iter()
        .next()
        .ok_or_else(|| "Empty CLIP text output".to_owned())
}

impl ClipTagger {
    pub fn load(dir: &Path) -> Result<Self, String> {
        if !clip_models_present(dir) {
            return Err(format!("Missing CLIP ViT-B/32 files in {}", dir.display()));
        }
        let env = crate::shared_ort_env()?;
        let (vision, ep) = build_clip_vision_session(env, dir)?;
        let is_directml = ep == "DirectML";
        tracing::info!(
            task = "clip_init",
            ep,
            "loaded CLIP ViT-B/32 vision session"
        );
        let vision_input = vision
            .inputs()
            .first()
            .map(|i| i.name().to_owned())
            .unwrap_or_else(|| "pixel_values".to_owned());

        let prompts: Vec<&str> = CLIP_CATEGORIES.iter().map(|(_, p)| *p).collect();
        let vecs = encode_text_prompts(dir, &prompts)?;
        let category_embeds = CLIP_CATEGORIES
            .iter()
            .zip(vecs)
            .map(|((cat, _), v)| (*cat, v))
            .collect();

        Ok(Self {
            vision,
            vision_input,
            is_directml,
            category_embeds,
        })
    }

    pub fn classify_image(&mut self, path: &Path) -> Result<ClipPrediction, String> {
        let rgb = crate::onnx_faces::decode_rgb_max_dim(path, 320)
            .ok_or_else(|| format!("Image open failed: {}", path.display()))?;
        self.classify_rgb(&rgb)
    }

    pub fn classify_rgb(&mut self, rgb: &RgbImage) -> Result<ClipPrediction, String> {
        let resized = image::imageops::resize(rgb, CLIP_SIZE, CLIP_SIZE, FilterType::Triangle);
        let s = CLIP_SIZE as usize;
        let plane = s * s;
        let mut blob = vec![0.0_f32; 3 * plane];
        for y in 0..s {
            for x in 0..s {
                let p = resized.get_pixel(x as u32, y as u32).0;
                let off = y * s + x;
                for c in 0..3 {
                    let norm01 = f32::from(p[c]) / 255.0;
                    blob[c * plane + off] = (norm01 - CLIP_MEAN[c]) / CLIP_STD[c];
                }
            }
        }
        let tensor = Tensor::from_array(([1usize, 3, s, s], blob))
            .map_err(|e| format!("CLIP vision tensor failed: {e}"))?;
        let outputs = self
            .vision
            .run(ort::inputs![self.vision_input.as_str() => tensor])
            .map_err(|e| format!("CLIP vision inference failed: {e}"))?;

        let mut img_emb: Option<Vec<f32>> = None;
        for (_, val) in outputs.iter() {
            if let Ok((shape, data)) = val.try_extract_tensor::<f32>() {
                if shape.last().copied() == Some(512) && data.len() == 512 {
                    img_emb = Some(l2_normalize(data.to_vec()));
                    break;
                }
            }
        }
        let emb = img_emb.ok_or_else(|| "CLIP image_embeds [1, 512] not found".to_owned())?;
        drop(outputs);
        Ok(self.score_embedding(&emb))
    }

    pub fn classify_batch_with_embeddings(
        &mut self,
        images: &[RgbImage],
        budget: &mut crate::gpu_pipeline::VramBudget,
    ) -> Result<Vec<(ClipPrediction, Vec<f32>)>, String> {
        // DirectML hangs/spills on CLIP ViT-B/32 when B > 1 on 3 GB Pascal GPUs; B=1 runs smoothly at ~27 img/s.
        let orig_bs = budget.batch_size;
        if self.is_directml {
            budget.batch_size = 1;
        }
        let embs = crate::gpu_pipeline::run_clip_batch(
            &mut self.vision,
            &self.vision_input,
            images,
            budget,
        );
        if self.is_directml {
            budget.batch_size = orig_bs;
        }
        Ok(embs?
            .into_iter()
            .map(|e| {
                let pred = self.score_embedding(&e);
                (pred, e)
            })
            .collect())
    }

    pub fn classify_batch(
        &mut self,
        images: &[RgbImage],
        budget: &mut crate::gpu_pipeline::VramBudget,
    ) -> Result<Vec<ClipPrediction>, String> {
        Ok(self
            .classify_batch_with_embeddings(images, budget)?
            .into_iter()
            .map(|(p, _)| p)
            .collect())
    }

    fn score_embedding(&self, emb: &[f32]) -> ClipPrediction {
        let mut logits: Vec<(&'static str, f32)> = self
            .category_embeds
            .iter()
            .map(|(cat, txt)| {
                let sim: f32 = emb.iter().zip(txt.iter()).map(|(a, b)| a * b).sum();
                (*cat, sim * 100.0)
            })
            .collect();
        let max_l = logits
            .iter()
            .map(|(_, l)| *l)
            .fold(f32::NEG_INFINITY, f32::max);
        let exps: Vec<f32> = logits.iter().map(|(_, l)| (*l - max_l).exp()).collect();
        let sum_exp: f32 = exps.iter().sum::<f32>().max(1e-9);

        let mut scored: Vec<(&'static str, f32)> = logits
            .drain(..)
            .zip(exps)
            .map(|((cat, _), e)| (cat, e / sum_exp))
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));

        let (primary, conf) = scored[0];
        let tags: Vec<String> = scored
            .iter()
            .filter(|(_, p)| *p >= 0.14)
            .take(3)
            .map(|(c, _)| (*c).to_owned())
            .collect();

        ClipPrediction {
            primary_category: primary.to_owned(),
            confidence: f64::from(conf),
            tags: if tags.is_empty() {
                vec![primary.to_owned()]
            } else {
                tags
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_clip_vit_b32_and_classifies_blank_when_present() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("models")
            .join("clip_vit_b32");
        if !clip_models_present(&dir) {
            return;
        }
        let mut tagger = ClipTagger::load(&dir).expect("load CLIP ViT-B/32");
        let blank = RgbImage::new(224, 224);
        let pred = tagger.classify_rgb(&blank).expect("classify blank");
        assert!(!pred.primary_category.is_empty());
        assert!(!pred.tags.is_empty());
        assert!(pred.confidence > 0.0 && pred.confidence <= 1.0);

        let mut budget = crate::gpu_pipeline::VramBudget {
            total_vram_mb: 3072,
            working_limit_mb: 2457,
            batch_size: 4,
            profile: crate::gpu_pipeline::PowerProfile::Turbo,
        };
        let preds = tagger
            .classify_batch(&[blank.clone(), blank], &mut budget)
            .expect("classify batch with padding");
        assert_eq!(preds.len(), 2);
    }
}
