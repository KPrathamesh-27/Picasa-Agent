use crate::l2_normalize;
use crossbeam_channel as chan;
use half::f16;
use image::{imageops::FilterType, RgbImage};
use ort::{environment::Environment, ep, session::Session, value::Tensor};
use rayon::prelude::*;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionProviderKind {
    TensorRt,
    Cuda,
    DirectMl,
    Cpu,
}

impl ExecutionProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TensorRt => "TensorRT",
            Self::Cuda => "CUDA",
            Self::DirectMl => "DirectML",
            Self::Cpu => "CPU",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerProfile {
    Turbo,
    Background,
}

#[derive(Debug, Clone)]
pub struct VramBudget {
    pub total_vram_mb: u64,
    pub working_limit_mb: u64,
    pub batch_size: usize,
    pub profile: PowerProfile,
}

impl VramBudget {
    pub fn detect(profile: PowerProfile) -> Self {
        let total_vram_mb = query_dedicated_vram_mb().unwrap_or(2048);
        let working_limit_mb = (total_vram_mb * 80) / 100;
        let base_batch = if working_limit_mb >= 4096 {
            48
        } else if working_limit_mb >= 2048 {
            32
        } else if working_limit_mb >= 1024 {
            16
        } else {
            8
        };
        let batch_size = match profile {
            PowerProfile::Turbo => base_batch,
            PowerProfile::Background => (base_batch / 2).max(2),
        };
        Self {
            total_vram_mb,
            working_limit_mb,
            batch_size,
            profile,
        }
    }

    /// Halves batch size on GPU OOM, returning `false` when already at 1.
    pub fn halve_on_oom(&mut self) -> bool {
        if self.batch_size <= 1 {
            return false;
        }
        self.batch_size = (self.batch_size / 2).max(1);
        true
    }
}

#[cfg(windows)]
fn query_dedicated_vram_mb() -> Option<u64> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    // Lightweight fallback-safe query; avoids adding dxgi feature churn while reading real adapter RAM.
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-Command",
        "(Get-CimInstance Win32_VideoController | Sort-Object AdapterRAM -Descending | Select-Object -First 1).AdapterRAM",
    ])
    .creation_flags(0x0800_0000);
    let out = cmd.output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    let bytes: u64 = s.trim().parse().ok()?;
    Some((bytes / (1024 * 1024)).max(512))
}

#[cfg(not(windows))]
fn query_dedicated_vram_mb() -> Option<u64> {
    None
}

#[cfg(windows)]
fn dll_available(candidates: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    candidates.iter().any(|name| {
        Command::new("where")
            .arg(name)
            .creation_flags(0x0800_0000)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    })
}

#[cfg(not(windows))]
fn dll_available(_candidates: &[&str]) -> bool {
    true
}

fn maybe_enable_profiling(
    builder: ort::session::builder::SessionBuilder,
    model_path: &Path,
    ep_name: &str,
) -> ort::session::builder::SessionBuilder {
    if std::env::var("PHOTOAGENT_ORT_PROFILE").as_deref() == Ok("1") {
        let stem = model_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("model");
        let prefix = format!("photoagent_ort_{stem}_{ep_name}");
        if let Ok(b) = builder.clone().with_profiling(&prefix) {
            tracing::info!(task = "ort_profile", model = %model_path.display(), ep = ep_name, prefix = %prefix, "ORT profiling enabled");
            return b;
        }
    }
    builder
}

/// Deterministic hardware fallback cascade: TensorRT (FP16 + cache) -> CUDA -> DirectML -> CPU.
/// Checks for native TensorRT/CUDA runtime libraries first so ORT does not silently fall back to CPU.
pub fn build_session_cascade(
    env: &Environment,
    model_path: &Path,
    trt_cache_dir: Option<&Path>,
) -> Result<(Session, ExecutionProviderKind), String> {
    // 1. TensorRT EP (Primary on NVIDIA with TensorRT runtime)
    if dll_available(&[
        "nvinfer_10.dll",
        "nvinfer_8.dll",
        "nvinfer.dll",
        "libnvinfer.so",
    ]) {
        if let Ok(builder) = Session::builder(env) {
            let mut trt = ep::TensorRT::default().with_fp16(true);
            if let Some(cache) = trt_cache_dir {
                let _ = std::fs::create_dir_all(cache);
                trt = trt
                    .with_engine_cache(true)
                    .with_engine_cache_path(cache.to_string_lossy().as_ref());
            }
            if let Ok(builder) = builder.with_execution_providers([trt.build()]) {
                let mut builder = maybe_enable_profiling(builder, model_path, "TensorRT");
                if let Ok(sess) = builder.commit_from_file(model_path) {
                    return Ok((sess, ExecutionProviderKind::TensorRt));
                }
            }
        }
    }

    // 2. CUDA EP (Secondary on NVIDIA)
    if dll_available(&["cudart64_12.dll", "cudart64_110.dll", "libcudart.so"]) {
        if let Ok(builder) = Session::builder(env) {
            let cuda = ep::CUDA::default();
            if let Ok(builder) = builder.with_execution_providers([cuda.build()]) {
                let mut builder = maybe_enable_profiling(builder, model_path, "CUDA");
                if let Ok(sess) = builder.commit_from_file(model_path) {
                    return Ok((sess, ExecutionProviderKind::Cuda));
                }
            }
        }
    }

    // 3. DirectML EP (Windows DX12 fallback for AMD/Intel/NVIDIA without CUDA toolkit)
    #[cfg(windows)]
    if let Ok(builder) = Session::builder(env) {
        if let Ok(builder) = builder.with_execution_providers([ep::DirectML::default().build()]) {
            let mut builder = maybe_enable_profiling(builder, model_path, "DirectML");
            if let Ok(sess) = builder.commit_from_file(model_path) {
                return Ok((sess, ExecutionProviderKind::DirectMl));
            }
        }
    }

    // 4. Bounded CPU EP fallback
    let sess = build_cpu_session(env, model_path)?;
    Ok((sess, ExecutionProviderKind::Cpu))
}

pub fn build_cpu_session(env: &Environment, model_path: &Path) -> Result<Session, String> {
    let threads = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(2, 6))
        .unwrap_or(4);
    let builder = Session::builder(env)
        .map_err(|e| format!("ORT builder failed: {e}"))?
        .with_intra_threads(threads)
        .map_err(|e| format!("ORT intra_threads failed: {e}"))?;
    let mut builder = maybe_enable_profiling(builder, model_path, "CPU");
    builder
        .commit_from_file(model_path)
        .map_err(|e| format!("Failed to load ONNX model {}: {e}", model_path.display()))
}

/// Fast JPEG/image decode via Windows WIC scaled decode with `zune-jpeg` fallback.
pub fn decode_rgb_fast(path: &Path, max_dim: u32) -> Option<RgbImage> {
    let bytes = std::fs::read(path).ok()?;
    if let Some(wic) = photoagent_metadata::try_decode_wic_small(&bytes, max_dim) {
        return Some(wic);
    }
    let is_jpeg = bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8;
    let rgb = if is_jpeg {
        let mut decoder = zune_jpeg::JpegDecoder::new(bytes.as_slice());
        if decoder.decode_headers().is_ok() {
            if let Ok(pixels) = decoder.decode() {
                if let Some((w, h)) = decoder.dimensions() {
                    RgbImage::from_raw(w as u32, h as u32, pixels)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    }
    .or_else(|| image::load_from_memory(&bytes).ok().map(|i| i.to_rgb8()))?;

    let (w, h) = (rgb.width(), rgb.height());
    if w <= max_dim && h <= max_dim {
        return Some(rgb);
    }
    let (nw, nh) = if w >= h {
        (
            max_dim,
            ((u64::from(h) * u64::from(max_dim)) / u64::from(w)).max(1) as u32,
        )
    } else {
        (
            ((u64::from(w) * u64::from(max_dim)) / u64::from(h)).max(1) as u32,
            max_dim,
        )
    };
    Some(image::imageops::resize(&rgb, nw, nh, FilterType::Triangle))
}

/// Stage 1 + Stage 2 producer-consumer pipeline:
/// `rayon`/worker threads decode JPEGs in parallel into bounded `crossbeam_channel`,
/// accumulating dynamic micro-batches up to `batch_size` (or `max_wait`).
pub fn stream_micro_batches<F>(
    paths: &[PathBuf],
    max_dim: u32,
    batch_size: usize,
    max_wait: Duration,
    consume_batch: F,
) where
    F: FnMut(Vec<(usize, RgbImage)>),
{
    stream_micro_batches_cancellable(paths, max_dim, batch_size, max_wait, || true, consume_batch);
}

pub fn stream_micro_batches_cancellable<C, F>(
    paths: &[PathBuf],
    max_dim: u32,
    batch_size: usize,
    max_wait: Duration,
    should_continue: C,
    mut consume_batch: F,
) where
    C: Fn() -> bool + Sync,
    F: FnMut(Vec<(usize, RgbImage)>),
{
    if paths.is_empty() || !should_continue() {
        return;
    }
    let (tx, rx) = chan::bounded::<(usize, RgbImage)>(batch_size * 2);
    let cont_ref = &should_continue;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            paths.par_iter().enumerate().for_each(|(idx, p)| {
                if !cont_ref() {
                    return;
                }
                if let Some(rgb) = decode_rgb_fast(p, max_dim) {
                    let _ = tx.send((idx, rgb));
                }
            });
            drop(tx);
        });

        let mut batch = Vec::with_capacity(batch_size);
        let mut deadline = Instant::now() + max_wait;
        loop {
            if !should_continue() {
                break;
            }
            let timeout = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(timeout) {
                Ok(item) => {
                    batch.push(item);
                    if batch.len() >= batch_size {
                        consume_batch(std::mem::take(&mut batch));
                        batch = Vec::with_capacity(batch_size);
                        deadline = Instant::now() + max_wait;
                    }
                }
                Err(chan::RecvTimeoutError::Timeout) => {
                    if !batch.is_empty() {
                        consume_batch(std::mem::take(&mut batch));
                        batch = Vec::with_capacity(batch_size);
                    }
                    deadline = Instant::now() + max_wait;
                }
                Err(chan::RecvTimeoutError::Disconnected) => {
                    if !batch.is_empty() {
                        consume_batch(batch);
                    }
                    break;
                }
            }
        }
    });
}

/// Batched ArcFace `[B, 3, 112, 112]` inference with `IoBinding` and automatic OOM batch halving.
pub fn run_arcface_batch(
    session: &mut Session,
    input_name: &str,
    crops: &[RgbImage],
    budget: &mut VramBudget,
) -> Result<Vec<Vec<f32>>, String> {
    if crops.is_empty() {
        return Ok(Vec::new());
    }
    let mut out_embeddings = Vec::with_capacity(crops.len());
    let mut offset = 0usize;
    while offset < crops.len() {
        let bs = budget.batch_size.min(crops.len() - offset);
        let chunk = &crops[offset..offset + bs];
        match run_arcface_chunk_iobinding(session, input_name, chunk) {
            Ok(mut embs) => {
                out_embeddings.append(&mut embs);
                offset += bs;
                if budget.profile == PowerProfile::Background {
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
            Err(err) => {
                let lower = err.to_ascii_lowercase();
                if (lower.contains("memory")
                    || lower.contains("alloc")
                    || lower.contains("oom")
                    || lower.contains("80070057")
                    || lower.contains("parameter is incorrect"))
                    && budget.halve_on_oom()
                {
                    tracing::warn!(
                        new_batch = budget.batch_size,
                        "GPU batch failed/OOM, halving batch size"
                    );
                    continue;
                }
                return Err(err);
            }
        }
    }
    Ok(out_embeddings)
}

fn run_arcface_chunk_iobinding(
    session: &mut Session,
    input_name: &str,
    crops: &[RgbImage],
) -> Result<Vec<Vec<f32>>, String> {
    let b = crops.len();
    let plane = 112 * 112;
    let mut blob = vec![0.0_f32; b * 3 * plane];
    blob.par_chunks_mut(3 * plane)
        .zip(crops.par_iter())
        .for_each(|(dst, crop)| {
            let resized = if crop.width() == 112 && crop.height() == 112 {
                std::borrow::Cow::Borrowed(crop)
            } else {
                std::borrow::Cow::Owned(image::imageops::resize(
                    crop,
                    112,
                    112,
                    FilterType::Triangle,
                ))
            };
            let raw = resized.as_raw();
            for i in 0..plane {
                let p = &raw[i * 3..i * 3 + 3];
                dst[i] = (f32::from(p[0]) - 127.5) / 127.5;
                dst[plane + i] = (f32::from(p[1]) - 127.5) / 127.5;
                dst[2 * plane + i] = (f32::from(p[2]) - 127.5) / 127.5;
            }
        });

    let tensor = Tensor::from_array(([b, 3, 112, 112], blob))
        .map_err(|e| format!("ArcFace batch tensor failed: {e}"))?;
    let out_name = session
        .outputs()
        .first()
        .map(|o| o.name().to_owned())
        .unwrap_or_else(|| "683".to_owned());

    let mut binding = session
        .create_binding()
        .map_err(|e| format!("IoBinding creation failed: {e}"))?;
    binding
        .bind_input(input_name, &tensor)
        .map_err(|e| format!("IoBinding input failed: {e}"))?;
    binding
        .bind_output_to_device(
            &out_name,
            &ort::memory::MemoryInfo::new(
                ort::memory::AllocationDevice::CPU,
                0,
                ort::memory::AllocatorType::Arena,
                ort::memory::MemoryType::Default,
            )
            .map_err(|e| format!("MemoryInfo failed: {e}"))?,
        )
        .map_err(|e| format!("IoBinding output failed: {e}"))?;

    let outputs = session
        .run_binding(&binding)
        .map_err(|e| format!("ArcFace IoBinding run failed: {e}"))?;
    let (_, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("ArcFace output extract failed: {e}"))?;

    let dim = data.len() / b;
    Ok(data
        .chunks_exact(dim)
        .map(|row| l2_normalize(row.to_vec()))
        .collect())
}

/// Batched CLIP ViT-B/32 `[B, 3, 224, 224]` inference with OOM halving.
pub fn run_clip_batch(
    session: &mut Session,
    input_name: &str,
    images: &[RgbImage],
    budget: &mut VramBudget,
) -> Result<Vec<Vec<f32>>, String> {
    if images.is_empty() {
        return Ok(Vec::new());
    }
    const MEAN: [f32; 3] = [0.48145466, 0.4578275, 0.40821073];
    const STD: [f32; 3] = [0.26862954, 0.26130258, 0.27577711];
    let plane = 224 * 224;
    let mut out = Vec::with_capacity(images.len());
    let mut offset = 0usize;

    while offset < images.len() {
        let fixed_bs = budget.batch_size.max(1);
        let actual_bs = fixed_bs.min(images.len() - offset);
        let chunk = &images[offset..offset + actual_bs];
        // Pad tail batches to fixed_bs so DirectML keeps a static [B, 3, 224, 224] shape.
        let mut blob = vec![0.0_f32; fixed_bs * 3 * plane];
        blob[..actual_bs * 3 * plane]
            .par_chunks_mut(3 * plane)
            .zip(chunk.par_iter())
            .for_each(|(dst, img)| {
                let resized = if img.width() == 224 && img.height() == 224 {
                    std::borrow::Cow::Borrowed(img)
                } else {
                    std::borrow::Cow::Owned(image::imageops::resize(
                        img,
                        224,
                        224,
                        FilterType::Triangle,
                    ))
                };
                let raw = resized.as_raw();
                for i in 0..plane {
                    let p = &raw[i * 3..i * 3 + 3];
                    dst[i] = (f32::from(p[0]) / 255.0 - MEAN[0]) / STD[0];
                    dst[plane + i] = (f32::from(p[1]) / 255.0 - MEAN[1]) / STD[1];
                    dst[2 * plane + i] = (f32::from(p[2]) / 255.0 - MEAN[2]) / STD[2];
                }
            });

        let tensor = Tensor::from_array(([fixed_bs, 3, 224, 224], blob))
            .map_err(|e| format!("CLIP batch tensor failed: {e}"))?;
        match session.run(ort::inputs![input_name => tensor]) {
            Ok(outputs) => {
                let mut found = None;
                for (_, val) in outputs.iter() {
                    if let Ok((shape, data)) = val.try_extract_tensor::<f32>() {
                        if shape.last().copied() == Some(512) && data.len() == fixed_bs * 512 {
                            found = Some(
                                data.chunks_exact(512)
                                    .take(actual_bs)
                                    .map(|r| l2_normalize(r.to_vec()))
                                    .collect::<Vec<_>>(),
                            );
                            break;
                        }
                    }
                }
                let mut embs = found.ok_or_else(|| "CLIP [B, 512] output missing".to_owned())?;
                out.append(&mut embs);
                offset += actual_bs;
            }
            Err(err) => {
                let lower = err.to_string().to_ascii_lowercase();
                if (lower.contains("memory") || lower.contains("alloc") || lower.contains("oom"))
                    && budget.halve_on_oom()
                {
                    continue;
                }
                return Err(format!("CLIP batch run failed: {err}"));
            }
        }
    }
    Ok(out)
}

/// FP16-quantized parallel similarity search (`E * E^T`) returning `(i, j, sim)` pairs >= `threshold`.
pub fn similarity_graph_fp16(embeddings: &[Vec<f32>], threshold: f32) -> Vec<(usize, usize, f32)> {
    let n = embeddings.len();
    if n < 2 {
        return Vec::new();
    }
    let packed: Vec<Vec<f16>> = embeddings
        .par_iter()
        .map(|v| v.iter().map(|&x| f16::from_f32(x)).collect())
        .collect();

    (0..n)
        .into_par_iter()
        .flat_map_iter(|i| {
            let a = &packed[i];
            let mut edges = Vec::new();
            for j in (i + 1)..n {
                let b = &packed[j];
                let mut sum = 0.0_f32;
                for (x, y) in a.iter().zip(b.iter()) {
                    sum += x.to_f32() * y.to_f32();
                }
                if sum >= threshold {
                    edges.push((i, j, sum));
                }
            }
            edges
        })
        .collect()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}
