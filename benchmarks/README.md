# Benchmark plan & measured results

Before performance claims, measure a synthetic corpus with 100k and 500k paths on HDD and SSD separately: enumeration rate, database insert rate, thumbnail generation, grid scroll frame time, and query latency. Record hardware, corpus mix, cold/warm cache state, concurrency, and p50/p95 values.

## Measured Catalogue Benchmark (`catalogue_bench --release`)
Command: `cargo run -p photoagent-catalogue --example catalogue_bench --release`
Corpus: 100,000 synthetic `ScannedMedia` rows + 10,000-row unchanged rescan root (110,000 total rows, Windows 11, SQLite WAL).

| Metric | Measured Result |
|---|---|
| 100k bulk `add_scan` | `13,478.7 ms` (`7,419 rows/sec`) |
| 10k unchanged incremental rescan | `95.1 ms` |
| Cold startup to first 100-item grid frame (110k-row DB) | `215.57 ms` |
| Page 0 (`LIMIT 100`) | `p50 = 3.57 ms`, `p95 = 5.59 ms` |
| Keyset Page (`LIMIT 100`) | `p50 = 3.48 ms`, `p95 = 4.59 ms` |
| Search `'trip'` (`LIMIT 100`) | `p50 = 44.60 ms`, `p95 = 59.21 ms` |
| AI Tag `'Travel'` (`LIMIT 100`) | `p50 = 211.97 ms`, `p95 = 259.18 ms` |

## Measured GPU / Intelligence Benchmark (`gpu_bench --release`)
Command: `cargo run -p photoagent-intelligence --example gpu_bench --release`
Hardware: `NVIDIA GeForce GTX 1050` (`3072 MB` VRAM, Windows 11, DirectML active EP).

| Metric | Measured Result |
|---|---|
| Parallel `zune-jpeg` decode (120 × 1024×768 → ≤640px) | `1.04 s` (`114.9 img/s`) |
| ArcFace (`w600k_r50.onnx`) CPU (`B=1`, 32 faces) | `4.06 s` (`7.9 faces/s`) |
| ArcFace (`w600k_r50.onnx`) DirectML (`B=1`, 128 faces) | `2.18 s` (`58.8 faces/s`, min cosine `0.999999`) |
| CLIP ViT-B/32 (`vision_model_quantized.onnx` CPU int8, 64 imgs) | `4.53 s` (`14.1 img/s`) |
| FP16 `E * E^T` similarity (`2000 × 512`) | `1,166.6 ms` (`2,928` edges) |
