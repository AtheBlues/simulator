# Training

Use the README commands to build and validate a dataset before training. The CPU environment uses the pinned Linux wheel set in `training/requirements-cpu.txt`. Training defaults to two CPU threads and zero loader workers. Optional CUDA use requires a compatible PyTorch build.

The loader letterboxes to 128 by 96 by default. RGB uses bilinear sampling and scales to [0, 1]. Masks use nearest-neighbour sampling and retain integer values. Letterbox pixels use 255 and are ignored by loss and metrics. The paired horizontal flip applies during standard training.

Batches contain float32 RGB in B×3×H×W and long labels in B×H×W. The model emits two logits per pixel. Cross-entropy weights background 1 and foreground 5. Validation and evaluation report aggregate IoU and Dice for each class. Weights and run settings are saved in SafeTensors. Evaluation can overlay the first predicted mask on the corresponding RGB frame. Use `--overfit 4` to diagnose the training path with a tiny subset scored on itself.

## Local M0 verification

The seed 42 release export wrote 120 PNG pairs across six courses with two workers. It measured 81.3 samples/s and averaged 119,651 image-plus-mask bytes per sample. The validator accepted 80 train, 20 validation and 20 test frames. A separate six-frame run produced identical course files, sample records, images, masks and previews with one and two workers.

Rust 1.98.1 passed formatting, Clippy and four unit tests. CPython 3.11.18 with PyTorch 2.7.1+cpu passed two unit tests and completed the README's two-epoch train/evaluate run. It predicted background at every pixel on the validation and test samples at that point, for foreground IoU and Dice of 0. The 40-epoch diagnostic with `--overfit 4` reached 0.903 foreground IoU and 0.949 Dice on those four training frames. These runs use generated data. Real camera evaluation is pending.

A separate 12-epoch run with the same training split reached 0.835 foreground IoU and 0.910 Dice on the validation course. Its checkpoint scored 0.828 IoU and 0.906 Dice on the 20 frames from the test course. Reproduce it with the README training command and `--epochs 12`, using a fresh checkpoint path, then run evaluation against that checkpoint. The test set covers one synthetic course.
