# 0001. Flat-floor CPU projection and file interchange

The dedicated AtheBlues/simulator checkout had no commits or remote refs when inspected on 2026-11-27. It is separate from the older AtheBlues monorepo. GitHub listed the dedicated remote as public, so implementation proceeds on an unpublished local branch.

Use one Rust package with track, render and dataset modules. A bounded grid walk keeps topology explicit. A pinhole camera ray meets the floor at the same point for RGB and class labels. This avoids needing a GPU, 3D engine or Python bindings for export. PNG and JSONL keep the first dataset inspectable and allow training to run independently. Reconsider 3D rendering when height, occlusion or sensor realism becomes necessary. Benchmark sharded storage once file I/O constrains training.
