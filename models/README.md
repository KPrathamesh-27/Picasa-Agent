# Local AI Models Directory

ONNX model binaries (`*.onnx`) are excluded by `.gitignore` because `vision_model.onnx` (~335 MB) and `w600k_r50.onnx` (~166 MB) exceed GitHub's 100 MB file limit.

Place your local ONNX models in the following layout before running `npm run tauri dev` or `npm run tauri build`:

```text
models/
├── buffalo_l/
│   ├── det_10g.onnx
│   └── w600k_r50.onnx
├── clip_vit_b32/
│   ├── merges.txt
│   ├── text_model_quantized.onnx
│   ├── vision_model.onnx
│   └── vocab.json
└── ultra_light/
    └── version-RFB-320.onnx
```

- **CLIP ViT-B/32** (`vision_model.onnx` FP32): Recommended for DirectML/CUDA/TensorRT GPU acceleration (including Pascal GTX 1050).
- **Face Detection** (`det_10g.onnx` + `w600k_r50.onnx`, or `version-RFB-320.onnx`): Opt-in only; face processing remains disabled until enabled in the People view.
