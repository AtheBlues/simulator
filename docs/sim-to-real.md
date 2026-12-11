# Sim-to-real evaluation

Calibrate the actual camera and record captures across several sessions, layouts, lighting conditions and mounting offsets. Confirm rights and remove unrelated identifying content. Assign splits by capture session and layout before choosing examples or tuning. Annotate a held-out real set with visible line pixels and review ambiguous cases together.

Compare synthetic-only, real-only and synthetic-pretrained models on the same held-out captures. Report foreground IoU and Dice with counts per failure condition. Review gaps, crossings, shadow, glare, blur and occlusion. Check whether predicted masks preserve the track geometry needed by downstream navigation. Treat any live robot trial as separate work.

## Capture handoff

Copy [the provisional robot profile](../configs/robot/provisional.toml) into ignored `output/`, then fill in the camera model and interface, raw RGB availability, capture resolution and frame rate, camera mount height and approximate pitch, effective track width, wheelbase, wheel diameter, motor and driver models, and onboard compute. Keep measured hardware details and calibration in the private consumer workspace. The committed profile is a simulation example. Raw frame access and onboard processing capability require bench measurements.

```sh
mkdir -p output
cp configs/robot/provisional.toml output/chassis.toml
cargo run --locked --release -- simulate --robot output/chassis.toml --out output/calibration-run
```

`[camera]` sets the simulated pinhole camera and mount. `[drive].track_m` sets the effective differential-drive track width. Wheelbase, wheel diameter and `[hardware]` record calibration metadata. The navigation tick stays at 50 ms. Physical camera FPS belongs to the capture record. `render` and `dataset` also accept `--robot` for the camera, with `--render-profile varied-v1` to sample appearance and mount perturbations around those values. Update intrinsics together with simulated resolution. For measured intrinsics, use pixel units at that resolution.

Capture a known 30 cm square and a checkerboard at several positions and distances with the camera fixed to its intended mount. Include straight lines, both turn directions, gaps and intersections across separate lighting and motion sessions. Save timestamps with the original frames and record camera settings, layout ID, session ID and conditions. Retain the original frames so changes in undistortion or resizing can be evaluated against the same capture. Split both layouts and sessions before annotation or model tuning.

Store captures and calibration outputs locally under ignored `output/` or outside the checkout. For separately developed components, exchange frames and masks through a documented file or process interface. Review applicable AGPL obligations for the actual distribution or deployment configuration before release.
