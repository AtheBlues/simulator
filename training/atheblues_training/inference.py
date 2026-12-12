# SPDX-License-Identifier: AGPL-3.0-only
import hashlib
import json
from functools import lru_cache
from pathlib import Path

import torch
from PIL import Image
from safetensors import safe_open

from .data import letterbox, tensor
from .model import Segmenter


def validate_checkpoint_manifest(checkpoint, metadata):
    """Validate the provenance sidecar required by M1 checkpoints."""
    manifest_schema = metadata.get("model_manifest_schema")
    if manifest_schema is None:
        return
    if manifest_schema != "1":
        raise ValueError(f"Unsupported model manifest schema: {manifest_schema}")

    checkpoint = Path(checkpoint).resolve(strict=True)
    manifest_path = Path(str(checkpoint) + ".manifest.json")
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise ValueError("Checkpoint is missing a valid provenance manifest") from error
    if (
        not isinstance(manifest, dict)
        or manifest.get("schema") != 1
        or manifest.get("weights") != checkpoint.name
    ):
        raise ValueError("Checkpoint provenance manifest does not match the weights")
    digest = hashlib.sha256()
    with checkpoint.open("rb") as file:
        for chunk in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(chunk)
    if manifest.get("weights_sha256") != digest.hexdigest():
        raise ValueError("Checkpoint provenance manifest checksum does not match the weights")


class Predictor:
    """A loaded SafeTensors segmenter that can be reused across frames."""

    def __init__(self, checkpoint, device="cpu"):
        self.checkpoint = Path(checkpoint).resolve()
        self.device = torch.device(device)
        torch.set_num_threads(1)
        with safe_open(self.checkpoint, framework="pt", device="cpu") as weights:
            metadata = weights.metadata() or {}
            validate_checkpoint_manifest(self.checkpoint, metadata)
            try:
                self.width = int(metadata["width"])
                self.height = int(metadata["height"])
                channels = int(metadata["channels"])
            except (KeyError, ValueError) as error:
                raise ValueError("Checkpoint is missing width, height, or channels metadata") from error
            if min(self.width, self.height, channels) < 1:
                raise ValueError("Checkpoint has invalid model dimensions")
            class_ids = metadata.get("class_ids")
            if class_ids is not None and json.loads(class_ids) != [0, 1]:
                raise ValueError("Checkpoint class IDs do not match binary line segmentation")
            self.model = Segmenter(channels).to(self.device)
            self.model.load_state_dict({name: weights.get_tensor(name) for name in weights.keys()})
        self.model.eval()

    def protected_model_paths(self):
        """Return the model files that exist now, including a newly added sidecar."""
        paths = [self.checkpoint]
        manifest_path = Path(str(self.checkpoint) + ".manifest.json")
        if manifest_path.exists():
            paths.append(manifest_path.resolve(strict=True))
        return tuple(paths)

    @torch.inference_mode()
    def predict_with_confidence(self, image):
        if not isinstance(image, Image.Image) or image.mode != "RGB":
            raise ValueError("Expected a PIL RGB image")
        if min(image.size) < 1:
            raise ValueError("Image dimensions must be positive")

        prepared, scaled, offset = letterbox(image, (self.width, self.height), (115, 115, 115))
        x = tensor(prepared).view(self.height, self.width, 3).permute(2, 0, 1).float().div_(255)
        logits = self.model(x.unsqueeze(0).to(self.device))
        if logits.shape != (1, 2, self.height, self.width):
            raise ValueError("Model returned an incompatible segmentation tensor")

        left, top = offset
        content = (slice(top, top + scaled[1]), slice(left, left + scaled[0]))
        probabilities = logits.softmax(1)[0, :, content[0], content[1]]
        confidence = float(probabilities.max(0).values.mean().item())
        labels = logits.argmax(1)[0].to(torch.uint8).cpu().contiguous()
        network_mask = Image.frombytes(
            "L", (self.width, self.height), bytes(labels.flatten().tolist())
        )
        # Remove padded pixels before restoring the original image resolution.
        unletterboxed = network_mask.crop((left, top, left + scaled[0], top + scaled[1]))
        mask = unletterboxed.resize(image.size, Image.Resampling.NEAREST)
        return mask, max(0.0, min(1.0, confidence))

    def __call__(self, image):
        return self.predict_with_confidence(image)[0]


@lru_cache(maxsize=4)
def _cached_predictor(path, device, size, modified_ns):
    del size, modified_ns
    return Predictor(path, device)


def load_predictor(checkpoint, device="cpu"):
    """Load and cache a predictor; reuse the result for a frame sequence."""
    path = Path(checkpoint).resolve(strict=True)
    stat = path.stat()
    return _cached_predictor(str(path), str(device), stat.st_size, stat.st_mtime_ns)
