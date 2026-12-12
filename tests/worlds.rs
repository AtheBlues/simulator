// SPDX-License-Identifier: AGPL-3.0-only
use serde_json::{Value, json};
use std::{
    io::{BufRead, Cursor, Read, Seek, Write},
    path::Path,
    process::{Command, Stdio},
};

type Frames = Vec<(Value, Vec<u8>)>;

fn runtime(args: &[&str], requests: &[Value]) -> Vec<u8> {
    let mut input = tempfile::tempfile().unwrap();
    for request in requests {
        writeln!(input, "{request}").unwrap();
    }
    input.rewind().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_atheblues-simulator"))
        .arg("runtime")
        .args(args)
        .stdin(Stdio::from(input))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(result.stderr.is_empty());
    result.stdout
}

fn frames(output: &[u8]) -> Frames {
    let mut stream = Cursor::new(output);
    let mut frames = Vec::new();
    let mut line = String::new();
    while stream.read_line(&mut line).unwrap() > 0 {
        let header: Value = serde_json::from_str(&line).unwrap();
        let size = header["observation"]["camera"]["bytes"]
            .as_u64()
            .unwrap_or(0);
        let mut bytes = vec![0; usize::try_from(size).unwrap()];
        stream.read_exact(&mut bytes).unwrap();
        frames.push((header, bytes));
        line.clear();
    }
    frames
}

fn reset(id: u32) -> Value {
    let mut camera: Value =
        serde_json::from_str(include_str!("../configs/cameras/default.json")).unwrap();
    for (field, scale) in [("fx", 0.1), ("fy", 0.1), ("cx", 0.1), ("cy", 0.1)] {
        camera[field] = json!(camera[field].as_f64().unwrap() * scale);
    }
    camera["width"] = json!(32);
    camera["height"] = json!(24);
    json!({
        "op":"reset","id":id,"seed":42,"camera":camera,
        "robot":{"lag_s":0.0,"max_wheel_accel_m_s2":100.0},
        "sensors":{"noise_amplitude":0.02,"encoders":true}
    })
}

fn step(id: u32, linear: f64, dt: f64) -> Value {
    json!({"op":"step","id":id,"dt_s":dt,"command":{"linear_m_s":linear,"angular_rad_s":0}})
}

fn evaluate(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn fault_profile_replays_capture_time_dropout_and_asymmetric_motion() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("faults.jsonl");
    let undelayed = temp.path().join("undelayed.json");
    std::fs::write(
        &undelayed,
        json!({
            "schema":1,"wheel_lag_s":[0.02,0.12],"wheel_slip_fraction":[0.02,0.18]
        })
        .to_string(),
    )
    .unwrap();
    let mut requests = vec![
        json!({"op":"hello","id":0,"version":1}),
        json!({"op":"hello","id":1,"version":2}),
        reset(2),
    ];
    // Include a rejected step and vary dt to distinguish capture time from
    // delivery time and delay-in-frames from delay-in-seconds.
    requests.extend([
        step(3, 0.25, 0.020),
        step(4, 0.25, 0.0001),
        step(5, 0.25, 0.030),
        step(6, 0.25, 0.020),
        step(7, 0.25, 0.020),
        json!({"op":"observe","id":8}),
        step(9, 0.25, 0.020),
        step(10, 0.25, 0.020),
        reset(11),
        json!({"op":"close","id":12}),
    ]);
    let profile = ["--fault-profile", "configs/faults/planar-smoke-v1.json"];
    let result = runtime(&profile, &requests);
    assert_eq!(result, runtime(&profile, &requests));
    assert_eq!(
        result,
        runtime(
            &[
                profile[0],
                profile[1],
                "--evaluate-route",
                "--evaluator-out",
                log.to_str().unwrap()
            ],
            &requests
        )
    );
    let delayed = frames(&result);
    let current = frames(&runtime(
        &["--fault-profile", undelayed.to_str().unwrap()],
        &requests,
    ));
    for (id, (header, _)) in delayed.iter().enumerate() {
        assert_eq!(header["id"], id);
        assert_eq!(header["version"], 2);
    }
    assert_eq!(delayed[0].0["error"]["code"], "unsupported_version");
    assert_eq!(delayed[4].0["error"]["code"], "invalid_step");
    for id in [2, 3, 7, 8, 11] {
        assert!(delayed[id].0["observation"].get("camera").is_none());
        assert!(delayed[id].1.is_empty());
        assert_eq!(
            delayed[id].0["observation"]["camera_status"],
            if [7, 8].contains(&id) {
                "dropout"
            } else {
                "warming_up"
            }
        );
    }
    assert_eq!(delayed[7].0["observation"], delayed[8].0["observation"]);
    for (delivered, source, capture_id, capture_time) in [
        (5, 2, 0, 0),
        (6, 3, 1, 20_000),
        (9, 6, 3, 70_000),
        (10, 7, 4, 90_000),
    ] {
        let obs = &delayed[delivered].0["observation"];
        assert_eq!(obs["camera_status"], "delayed");
        assert_eq!(obs["camera"]["frame_id"], capture_id);
        assert_eq!(obs["camera"]["time_us"], capture_time);
        assert_eq!(obs["camera"], current[source].0["observation"]["camera"]);
        assert_eq!(delayed[delivered].1, current[source].1);
        assert_eq!(
            obs["reflectance"],
            current[delivered].0["observation"]["reflectance"]
        );
        assert_eq!(
            obs["wheel_rad_s"],
            current[delivered].0["observation"]["wheel_rad_s"]
        );
        assert!(obs["time_us"].as_u64().unwrap() > capture_time);
        for key in ["pose", "route", "course", "seed"] {
            assert!(obs.get(key).is_none());
        }
    }
    let truth = evaluate(&log);
    assert_eq!(truth.len(), 8);
    let wheel = &truth[1]["wheel_m_s"];
    assert!(wheel[0].as_f64().unwrap() > wheel[1].as_f64().unwrap());
    assert_ne!(
        truth[1]["pose"]["heading_rad"],
        truth[0]["pose"]["heading_rad"]
    );
    assert_eq!(truth.last().unwrap()["frame_id"], 0);
    assert_eq!(truth.last().unwrap()["pose"], truth[0]["pose"]);
}

#[test]
fn boundary_fixture_finishes_and_reverses_with_truth_isolated_from_v1() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("route.jsonl");
    let mut requests = vec![json!({"op":"hello","id":0,"version":1}), reset(1)];
    for id in 2..40 {
        requests.push(step(id, if id < 34 { 0.5 } else { -0.5 }, 0.1));
    }
    requests.push(json!({"op":"close","id":40}));
    let args = ["--course", "fixtures/worlds-v1/boundary-recovery.json"];
    let wire = runtime(&args, &requests);
    assert_eq!(
        wire,
        runtime(
            &[
                args[0],
                args[1],
                "--evaluate-route",
                "--evaluator-out",
                log.to_str().unwrap()
            ],
            &requests
        )
    );
    let entries = evaluate(&log);
    assert_eq!(entries.len(), 39);
    assert_eq!(entries[0]["route"]["outcome"], "running");
    assert_eq!(entries[31]["route"]["outcome"], "finished");
    assert_eq!(entries[31]["route"]["at_grid_boundary"], true);
    assert_eq!(entries[31]["pose"]["xy_m"][0], 1.5);
    assert_eq!(entries[33]["route"]["at_grid_boundary"], false);
    assert!(entries[33]["pose"]["xy_m"][0].as_f64().unwrap() < 1.5);
    for (header, _) in frames(&wire) {
        if let Some(obs) = header.get("observation") {
            assert!(obs.get("camera_status").is_none());
            assert!(obs["camera"].get("frame_id").is_none());
            assert!(obs.get("route").is_none());
        }
    }
}

#[test]
fn rejects_invalid_profiles_before_serving_requests() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("invalid.json");
    for (invalid, message) in [
        (json!({"schema": 0}), "unsupported fault profile schema"),
        (
            json!({"schema": 1, "camera_delay_frames": 33}),
            "camera delay exceeds",
        ),
        (
            json!({"schema": 1, "camera_drop_every": 0}),
            "dropout period must be positive",
        ),
        (
            json!({"schema": 1, "wheel_lag_s": [0.0, 3.0]}),
            "wheel setting out of range",
        ),
        (
            json!({"schema": 1, "wheel_slip_fraction": [-0.1, 0.1]}),
            "wheel setting out of range",
        ),
        (json!({"schema": 1, "extra": true}), "unknown field"),
    ] {
        std::fs::write(&path, invalid.to_string()).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_atheblues-simulator"))
            .args(["runtime", "--fault-profile", path.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(!result.status.success(), "accepted {invalid}");
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains(message));
    }
}

#[test]
fn asymmetric_ground_slip_leaves_encoder_rates_equal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slip.json");
    let log = dir.path().join("slip.jsonl");
    std::fs::write(&path, r#"{"schema":1,"wheel_slip_fraction":[0.0,0.5]}"#).unwrap();
    let replies = frames(&runtime(
        &[
            "--fault-profile",
            path.to_str().unwrap(),
            "--evaluator-out",
            log.to_str().unwrap(),
        ],
        &[
            json!({"op":"hello","id":0,"version":2}),
            reset(1),
            step(2, 0.25, 0.020),
            json!({"op":"close","id":3}),
        ],
    ));
    let observation = &replies[2].0["observation"];
    assert_eq!(observation["camera_status"], "current");
    assert_eq!(observation["camera"]["frame_id"], 1);
    let shafts = &observation["wheel_rad_s"];
    assert_eq!(shafts[0], shafts[1]);
    let truth = evaluate(&log);
    let yaw_change = truth[1]["pose"]["heading_rad"].as_f64().unwrap()
        - truth[0]["pose"]["heading_rad"].as_f64().unwrap();
    let clockwise_yaw = yaw_change.rem_euclid(std::f64::consts::TAU);
    assert!(clockwise_yaw > 0.0 && clockwise_yaw < 0.02);
}
