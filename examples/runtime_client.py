#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Dependency-free client and deterministic smoke test for simulator runtime v1."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess


VERSION = 1
MAX_JSON_LINE = 16 * 1024
MAX_WIDTH = 640
MAX_HEIGHT = 480
MAX_STEPS = 1000


class RuntimeClient:
    """Run one simulator subprocess and exchange one request at a time."""

    def __init__(self, executable, course=None, evaluator_out=None):
        command = [str(executable), "runtime"]
        if course is not None:
            command.extend(["--course", str(course)])
        if evaluator_out is not None:
            command.extend(["--evaluator-out", str(evaluator_out)])
        self._process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        self._next_id = 0

    def __enter__(self):
        try:
            self.exchange("hello", version=VERSION)
        except BaseException:
            self._shutdown()
            raise
        return self

    def __exit__(self, exc_type, exc_value, traceback):
        try:
            if exc_type is None:
                self.exchange("close")
        finally:
            self._shutdown()

    def _shutdown(self):
        process = self._process
        try:
            process.stdin.close()
            try:
                process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        finally:
            process.stdout.close()

    def exchange(self, op, **fields):
        """Return the response object and packed RGB8 bytes (if present)."""
        request_id = self._next_id
        request = {**fields, "id": request_id, "op": op}
        line = (json.dumps(request, allow_nan=False) + "\n").encode("utf-8")
        if len(line) > MAX_JSON_LINE:
            raise ValueError("Request exceeds runtime v1 line limit")
        self._next_id += 1
        self._process.stdin.write(line)
        self._process.stdin.flush()

        output = self._process.stdout
        header = output.readline(MAX_JSON_LINE + 1)
        if len(header) > MAX_JSON_LINE or not header.endswith(b"\n"):
            raise RuntimeError("Missing or oversized runtime response")
        response = json.loads(header)
        if response["id"] != request_id or response["version"] != VERSION:
            raise RuntimeError("Unexpected response ID or protocol version")
        if not response["ok"]:
            error = response["error"]
            raise RuntimeError(f'{error["code"]}: {error["message"]}')

        observation = response.get("observation")
        if observation is None:
            return response, b""
        camera = observation["camera"]
        width, height = camera["width"], camera["height"]
        if (
            type(width) is not int
            or type(height) is not int
            or not 8 <= width <= MAX_WIDTH
            or not 8 <= height <= MAX_HEIGHT
        ):
            raise RuntimeError("Invalid runtime frame dimensions")
        stride = width * 3
        frame_bytes = stride * height
        if (
            camera["format"] != "RGB8"
            or camera["stride"] != stride
            or camera["bytes"] != frame_bytes
        ):
            raise RuntimeError("Invalid runtime RGB8 metadata")
        rgb = output.read(frame_bytes)
        if len(rgb) != frame_bytes:
            raise RuntimeError("Truncated runtime RGB8 payload")
        return response, rgb


def episode_requests(seed, steps, reflectance):
    yield {"op": "reset", "seed": seed, "sensors": {"enabled": reflectance}}
    yield {"op": "observe"}
    for _ in range(steps):
        yield {
            "op": "step",
            "command": {"linear_m_s": 0.1, "angular_rad_s": 0.2},
            "dt_s": 0.02,
        }


def run_sequence(client, requests, capture=None):
    """Hash the accepted observations and check that observe leaves them stable."""
    digest = hashlib.sha256()
    previous = None
    for request in requests:
        op = request["op"]
        response, rgb = client.exchange(op, **{k: v for k, v in request.items() if k != "op"})
        observation = response["observation"]
        if op == "observe" and previous != (observation, rgb):
            raise RuntimeError("Observe changed the simulation state")
        if capture is not None:
            capture({"request": request, "observation": observation}, rgb)
        digest.update((json.dumps(observation, sort_keys=True) + "\n").encode("utf-8"))
        digest.update(rgb)
        previous = observation, rgb
    if previous is None:
        raise RuntimeError("Trace contains no observations")
    return digest.hexdigest(), *previous


def record_sequence(client, requests, directory):
    directory.mkdir()
    observations = 0
    with (directory / "trace.jsonl").open("x", encoding="utf-8") as trace:
        with (directory / "frames.rgb").open("xb") as frames:
            def capture(record, rgb):
                nonlocal observations
                trace.write(json.dumps(record) + "\n")
                frames.write(rgb)
                observations += 1

            result = run_sequence(client, requests, capture)

    completion = directory / "complete.json"
    with completion.open("x", encoding="utf-8") as marker:
        json.dump({"schema": 1, "observations": observations}, marker)
        marker.write("\n")
        marker.flush()
        os.fsync(marker.fileno())
    return result


def replay_sequence(client, directory):
    try:
        completion = json.loads((directory / "complete.json").read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise RuntimeError("Recording has no valid completion record") from error
    if not isinstance(completion, dict):
        raise RuntimeError("Recording has an invalid completion record")
    expected_count = completion.get("observations")
    if (
        type(completion.get("schema")) is not int
        or completion["schema"] != 1
        or type(expected_count) is not int
        or not 1 <= expected_count <= MAX_STEPS + 2
    ):
        raise RuntimeError("Recording has an invalid completion record")

    with (directory / "trace.jsonl").open("r", encoding="utf-8") as trace:
        with (directory / "frames.rgb").open("rb") as frames:
            records = map(json.loads, trace)
            expected = None
            record_count = 0

            def requests():
                nonlocal expected, record_count
                for index, expected in enumerate(records):
                    if index >= expected_count:
                        raise RuntimeError("Trace exceeds the completion record count")
                    record_count = index + 1
                    yield expected["request"]

            def compare(record, rgb):
                if record != expected or frames.read(len(rgb)) != rgb:
                    raise RuntimeError("Recorded observation or RGB bytes differ")

            result = run_sequence(client, requests(), compare)
            if record_count != expected_count:
                raise RuntimeError("Trace observation count disagrees with completion record")
            if frames.read(1):
                raise RuntimeError("Extra bytes in recorded RGB stream")
            return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--simulator", type=Path, default="target/debug/atheblues-simulator")
    parser.add_argument("--course", type=Path)
    parser.add_argument("--evaluator-out", type=Path, help="Record true state to a fresh JSONL file")
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--steps", type=int, default=5)
    parser.add_argument("--no-reflectance", action="store_true")
    parser.add_argument("--ppm", type=Path, help="Save the final RGB8 frame as PPM")
    traces = parser.add_mutually_exclusive_group()
    traces.add_argument("--record", type=Path, help="Record a bounded run to this new directory")
    traces.add_argument("--replay", type=Path, help="Replay requests and compare a recorded run")
    args = parser.parse_args()
    if not 0 <= args.steps <= MAX_STEPS:
        parser.error(f"--steps must be between 0 and {MAX_STEPS}")
    with RuntimeClient(args.simulator, args.course, args.evaluator_out) as client:
        if args.replay is not None:
            result = replay_sequence(client, args.replay)
        else:
            reflectance = not args.no_reflectance
            requests = list(episode_requests(args.seed, args.steps, reflectance))
            if args.record is None:
                result = run_sequence(client, requests)
            else:
                result = record_sequence(client, requests, args.record)
            replay = run_sequence(client, requests)
            if result[0] != replay[0]:
                raise RuntimeError("Repeated commands produced different observations")
            if reflectance and len(result[1].get("reflectance", [])) != 5:
                raise RuntimeError("Expected five reflectance readings")
            if not reflectance and "reflectance" in result[1]:
                raise RuntimeError("Expected reflectance to be disabled")
    digest, observation, rgb = result
    camera = observation["camera"]
    if args.ppm is not None:
        ppm_header = f'P6\n{camera["width"]} {camera["height"]}\n255\n'
        args.ppm.write_bytes(ppm_header.encode("ascii") + rgb)
    print(json.dumps({"observation": observation, "replay_sha256": digest}, sort_keys=True))


if __name__ == "__main__":
    main()
