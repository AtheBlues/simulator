# Training and inference

> Deprecated pending the [RCJ27 training migration](training-migration.md).

Use the README commands to generate and validate a synthetic dataset before training. Create the CPU environment from the repository root, then run the commands in this guide from the repository's `training/` directory. The CPU environment uses the pinned Linux wheel set in `training/requirements-cpu.txt`. Training defaults to a one-thread CPU budget and zero loader workers; optional CUDA requires a compatible PyTorch build.

The loader letterboxes RGB images to 128 by 96 by default. RGB uses bilinear sampling and scales to [0, 1]. Masks use nearest-neighbour sampling and retain integer values. Letterbox pixels use 255 and are ignored by loss and metrics. The paired horizontal flip applies during standard training. Batches contain float32 RGB in B×3×H×W and long labels in B×H×W. The model emits two logits per pixel. Cross-entropy weights background 1 and foreground 5.

## Reproducible checkpoint

Training uses the supplied seed for model initialization, batch shuffling, and augmentation, enables deterministic PyTorch algorithms, and saves only SafeTensors weights. A run writes a neighboring `.safetensors.manifest.json` with the model version and architecture, input and letterbox settings, ordered class IDs, training options, runtime versions, validation scores, generator provenance, and a digest of `dataset.json` plus `samples.jsonl`. The SafeTensors metadata carries the model dimensions and preprocessing contract needed by inference. The v1 dataset files and their fields are unchanged.

```sh
../.venv/bin/python -m atheblues_training.train \
  --dataset ../output/quickstart/dataset \
  --epochs 12 --seed 42 --workers 0 \
  --checkpoint ../output/line-model.safetensors
../.venv/bin/python -m atheblues_training.evaluate \
  --dataset ../output/quickstart/dataset \
  --checkpoint ../output/line-model.safetensors
```

Evaluation reports the original aggregate foreground and background IoU/Dice metrics plus `per_layout`, keyed by v1 `course_id` (one generated layout per course). Padding pixels are excluded. The train command also records its last validation result in the model manifest. `--overfit 4` remains a diagnostic that trains and scores on the first four training frames; those scores are not held-out results. Use a fresh checkpoint path for every training run.

## Frame and sequence inference

The CLI accepts one image or a directory of frames. Directory entries are processed in filename order. A sequence writes one L8 PNG per frame plus `predictions.jsonl`, which records input, output, dimensions, and mean pixel confidence. Use a fresh output directory for each sequence run. Single-image inference and capture prediction exports also refuse to replace existing files, so completed masks and their sequence index remain paired. The output mask is restored to the source image dimensions after removing letterbox padding and contains only ID 0 (background) and ID 1 (visible black line).

```sh
../.venv/bin/python -m atheblues_training.infer \
  --checkpoint ../output/line-model.safetensors \
  --input ../output/camera-frame.jpg \
  --output ../output/camera-frame-mask.png

../.venv/bin/python -m atheblues_training.infer \
  --checkpoint ../output/line-model.safetensors \
  --input ../output/frames \
  --output ../output/frame-masks
```

For video, extract a deterministic set of numbered frames first (for example with `ffmpeg -i capture.mp4 ../output/frames/frame-%06d.png`), then pass that directory. The Python API loads once and caches the model for persistent frame loops:

```python
from PIL import Image
from atheblues_training.inference import load_predictor

predict = load_predictor("../output/line-model.safetensors", device="cpu")
with Image.open("../output/camera-frame.jpg") as frame:
    rgb = frame.convert("RGB")
    mask, confidence = predict.predict_with_confidence(rgb)
    mask.save("../output/camera-frame-mask.png")
```

`load_predictor(checkpoint, device="cpu")` returns a callable that accepts a PIL RGB image and returns a same-size PIL `L` mask with IDs 0/1. Its `predict_with_confidence(image)` method returns that mask and a finite scalar in [0, 1], computed as mean maximum softmax probability over the unpadded image area. This score is not calibrated as a probability of navigation success. Inference uses the same RGB fill, bilinear resize, scale rounding, centering, and normalization as training.

## Local real-capture evaluation

Real evaluation uses a separate local capture-set format and does not change the synthetic v1 dataset schema. Keep captures and annotations under an ignored local output directory. Annotate each frame at its original resolution as an 8-bit grayscale PNG: 0 for background and 1 for visible black line. The evaluator requires a complete binary mask; do not mark ambiguous or occluded pixels as line.

Arrange a set as follows:

```text
output/real-captures/
  capture.json
  samples.jsonl
  images/frame-000001.jpg
  images/frame-000002.jpg
  masks/frame-000001.png
  masks/frame-000002.png
```

`capture.json` stores `{"schema": 1, "sessions": [...]}`. Each session entry has a unique `session_id`, a `camera` object, and provenance such as source recording, capture date, resolution/FPS, mount height/pitch/yaw, and notes. Do not guess missing calibration values: leave them null or label them approximate. Each `samples.jsonl` row contains a unique sample ID, safe paths relative to the set, session ID, layout ID, and a split:

```json
{"sample_id":"frame-000001","image":"images/frame-000001.jpg","mask":"masks/frame-000001.png","session_id":"session-2027-01-10-a","layout_id":"tile-course-a","split":"test","timestamp_ms":0}
```

Keep every recording session and physical layout in exactly one split. The evaluator rejects session or layout leakage. The following command scores only the held-out `test` split, reports aggregate and per-layout/per-session metrics at original image resolution, and can save the predicted masks for inspection:

```sh
../.venv/bin/python -m atheblues_training.real_eval \
  --capture ../output/real-captures \
  --checkpoint ../output/line-model.safetensors \
  --split test \
  --predictions ../output/real-predictions
```

This gives Jack a direct path from recorded frames and local annotations to held-out metrics once camera captures arrive. No real capture or calibration result is present in this checkout. Evaluation does not calibrate the camera, decode video, tune the model, or report Raspberry Pi latency; those remain separate steps. Never commit private captures, annotations, predictions, checkpoints, or run logs.

## Current evidence and limitations

The historical M0 runs below are repository notes, not results from this inference implementation. They used generated data only. The 12-epoch run reported 0.828 foreground IoU and 0.906 Dice on 20 test frames from one synthetic course; real camera evaluation was pending. New fixed-suite M0/M1 comparisons are owned by the integration manager and should be recorded there with their actual run commands and output.

Binary segmentation only detects visible line pixels. It does not infer junction intent, markers, route choice, or a calibrated steering observation by itself. Confidence is an uncalibrated model score. The CPU latency measured in this environment is not an onboard robot benchmark.
