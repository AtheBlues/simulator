# Simulator integration contracts

The simulator owns world generation, rendering, simulated sensors, evaluator
truth, data export and these versioned interfaces. The RCJ27 consumer owns
robot calibration, model preprocessing, training, weights, inference and
competition decisions. The consumer can launch the simulator as a separate
executable and read neutral files or its subprocess protocol.

- [Dataset v1 contract and fixture](dataset-v1.md)
- [Subprocess runtime v1 contract and client](runtime-v1.md)
- [Opt-in runtime v2 fault contract](runtime-v2-faults.md)
- [Planar world regressions](../world-regressions.md)

## M2 integration plan

The local integration base is `3db8be25788afea8643fd5ec13a8bfe905900923`.
M1 already has flat geometry, seeded domain variation, a grouped v1 export,
and a fixed-step RGB navigation demo with deterministic replay. Its binary
mask worker protocol is for an optional perception backend within the
existing demo. M2 adds a controller-facing protocol, retaining the M1 CLI.

- Worlds worktree owns tile geometry, rendering and image fixtures.
- Runtime worktree owns controller transport, dynamics, sensors and client.
- Dataset worktree owns the exporter and validation and the reader example.
- Integration owns documentation, CI, migration and combined verification.

Dataset v1 keeps the two exact L8 class values and existing RGB8, manifest,
and JSONL layout. Additions must keep old readers working. The subprocess
protocol starts at v1 with version negotiation, seed-based reset, observation,
step and close. RGB8 has explicit frame dimensions and byte layout. Only the
evaluator and offline artifacts carry route and ground truth. The world frame
is X east, Y south, height up. Positive yaw rotates X toward Y, distances use
metres, and time advances in simulation seconds.

Integrate geometry, then runtime, then data and tooling. Verify each layer
against M1, run the camera demo and deterministic replay, and run the public
clients in a clean Rust environment with no model or training dependency.
