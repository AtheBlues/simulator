# SPDX-License-Identifier: AGPL-3.0-only
"""Path checks shared by commands that export predicted masks."""

import os
from pathlib import Path


def reject_input_overwrite(inputs, outputs):
    source_paths = [Path(path).resolve(strict=True) for path in inputs]
    source_set = set(source_paths)
    for output in outputs:
        output = Path(output)
        if output.resolve() in source_set:
            raise ValueError(f"Output would overwrite an input file: {output}")
        if output.exists() and any(os.path.samefile(output, source) for source in source_paths):
            raise ValueError(f"Output would overwrite an input file: {output}")
