# SPDX-License-Identifier: AGPL-3.0-only
"""Path checks shared by commands that export predicted masks."""

from pathlib import Path


def reject_input_overwrite(inputs, outputs):
    source_paths = [Path(path).resolve(strict=True) for path in inputs]
    source_set = set(source_paths)
    source_identities = set()
    for source in source_paths:
        stat = source.stat()
        source_identities.add((stat.st_dev, stat.st_ino))
    for output in outputs:
        output = Path(output)
        if output.resolve() in source_set:
            raise ValueError(f"Output would overwrite an input file: {output}")
        if output.exists():
            stat = output.stat()
            if (stat.st_dev, stat.st_ino) in source_identities:
                raise ValueError(f"Output would overwrite an input file: {output}")


def reject_existing_outputs(outputs):
    for output in outputs:
        output = Path(output)
        if output.exists() or output.is_symlink():
            raise ValueError(f"Output already exists: {output}")


def save_png_new(image, output):
    """Write a PNG only when its destination does not already exist."""
    with Path(output).open("xb") as destination:
        image.save(destination, format="PNG")
