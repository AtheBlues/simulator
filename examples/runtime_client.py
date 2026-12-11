#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Dependency-free client and deterministic smoke test for simulator runtime v1."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess


VERSION = 1
MAX_JSON_LINE = 16 * 1024
MAX_WIDTH = 640
MAX_HEIGHT = 480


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


def run_sequence(client, seed, steps, reflectance):
    """Exercise reset, observe and step. Hash all observation headers and frames."""
    digest = hashlib.sha256()
    response, rgb = client.exchange("reset", seed=seed, sensors={"enabled": reflectance})
    initial = response["observation"]
    observed, observed_rgb = client.exchange("observe")
    if observed["observation"] != initial or observed_rgb != rgb:
        raise RuntimeError("Observe changed the simulation state")
    observation = initial
    for step in range(steps + 1):
        if step:
            response, rgb = client.exchange(
                "step",
                command={"linear_m_s": 0.1, "angular_rad_s": 0.2},
                dt_s=0.02,
            )
            observation = response["observation"]
        digest.update((json.dumps(observation, sort_keys=True) + "\n").encode("utf-8"))
        digest.update(rgb)
    if reflectance and len(observation.get("reflectance", [])) != 5:
        raise RuntimeError("Expected five reflectance readings")
    if not reflectance and "reflectance" in observation:
        raise RuntimeError("Expected reflectance to be disabled")
    return digest.hexdigest(), observation, rgb


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--simulator", type=Path, default="target/debug/atheblues-simulator")
    parser.add_argument("--course", type=Path)
    parser.add_argument("--evaluator-out", type=Path, help="Record true state to a fresh JSONL file")
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--steps", type=int, default=5)
    parser.add_argument("--no-reflectance", action="store_true")
    parser.add_argument("--ppm", type=Path, help="Save the final RGB8 frame as PPM")
    args = parser.parse_args()
    if args.steps < 0:
        parser.error("--steps must be nonnegative")
    with RuntimeClient(args.simulator, args.course, args.evaluator_out) as client:
        result = run_sequence(client, args.seed, args.steps, not args.no_reflectance)
        replay = run_sequence(client, args.seed, args.steps, not args.no_reflectance)
    if result[0] != replay[0]:
        raise RuntimeError("Repeated commands produced different observations")
    digest, observation, rgb = result
    camera = observation["camera"]
    if args.ppm is not None:
        ppm_header = f'P6\n{camera["width"]} {camera["height"]}\n255\n'
        args.ppm.write_bytes(ppm_header.encode("ascii") + rgb)
    print(json.dumps({"observation": observation, "replay_sha256": digest}, sort_keys=True))


if __name__ == "__main__":
    main()
