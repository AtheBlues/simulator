# Changelog

## Unreleased M2

- Added runtime protocol v1 with bounded differential drive, a simulation clock, camera and reflectance observations, standalone recording and replay, and a separate evaluator log.
- Added mirrored planar intersections with green RGB markers and optional labeled gallery output.
- Hardened v1 dataset validation and added a model-neutral reader and a three-sample fixture.
- Removed training dependencies from default setup and CI. The legacy package remains available pending private migration confirmation.

## 0.1.0, M0 and M1

- Seeded square-tile geometry, CPU perspective rendering, paired PNG labels and grouped exports.
- Added reproducible camera and appearance variation, camera-driven simulation, replay and opt-in subprocess perception.
- Added legacy CPU segmentation training and evaluation with SafeTensors weights.
