#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Frozen open-loop runtime v1 transport/physics smoke fixture.

This client selects commands only from the integer step index. It reads and
checks each observation, including raw RGB8 bytes and reflectance, but never
uses observations to choose commands. It does not navigate or measure robot
performance.
"""

from __future__ import annotations

import argparse
from collections.abc import Mapping, Sequence
import hashlib
import json
import math
import os
from pathlib import Path
import selectors
import subprocess
import sys
import tempfile
import threading
import time
from typing import Any


VERSION = 1
MAX_SAFE_INTEGER = (1 << 53) - 1
MAX_HEADER_BYTES = 64 * 1024
MAX_FRAME_BYTES = 640 * 480 * 3
MAX_STDIO_CAPTURE_BYTES = 16 * 1024
MAX_EVALUATOR_LINE_BYTES = 8 * 1024
IO_TIMEOUT_SECONDS = 5.0
SHUTDOWN_TIMEOUT_SECONDS = 3.0
FIXTURE_PATH = Path(__file__).with_name("fixtures") / "runtime-probe-v1.json"
CAMERA_DEFAULT_PATH = Path(__file__).parents[1] / "configs" / "cameras" / "default.json"


class ProbeFailure(RuntimeError):
    """An explicit protocol or acceptance failure, optionally tied to a step."""

    def __init__(
        self,
        message: str,
        *,
        step_index: int | None = None,
        seed: int | None = None,
        failure_stage: str | None = None,
        run_index: int | None = None,
        simulator_sha256: str | None = None,
    ):
        super().__init__(message)
        self.step_index = step_index
        self.seed = seed
        self.failure_stage = failure_stage
        self.run_index = run_index
        self.simulator_sha256 = simulator_sha256


class ProtocolFailure(ProbeFailure):
    """Malformed, truncated, timed out, or otherwise invalid runtime framing."""


class CappedPipeCollector:
    """Drain a child pipe while retaining only its final bounded diagnostic bytes."""

    def __init__(self, pipe, cap: int = MAX_STDIO_CAPTURE_BYTES):
        self._fd = pipe.fileno()
        self._cap = cap
        self._tail = bytearray()
        self._total = 0
        self._lock = threading.Lock()
        self._thread = threading.Thread(target=self._drain, daemon=True)
        self._thread.start()

    def _drain(self) -> None:
        while True:
            try:
                chunk = os.read(self._fd, 4096)
            except OSError:
                return
            if not chunk:
                return
            with self._lock:
                self._total += len(chunk)
                self._tail.extend(chunk)
                overflow = len(self._tail) - self._cap
                if overflow > 0:
                    del self._tail[:overflow]

    def finish(self, timeout: float = 2.0) -> str:
        self._thread.join(timeout)
        with self._lock:
            tail = bytes(self._tail)
            total = self._total
        text = tail.decode("utf-8", errors="replace").strip()
        if total > len(tail):
            notice = f"[diagnostic output truncated; retained final {len(tail)} of {total} bytes]"
            text = f"{notice}\n{text}" if text else notice
        return text


def canonical_json(value: Any) -> bytes:
    return json.dumps(
        value,
        sort_keys=True,
        separators=(",", ":"),
        ensure_ascii=False,
        allow_nan=False,
    ).encode("utf-8")


def load_fixture() -> dict[str, Any]:
    try:
        fixture = json.loads(FIXTURE_PATH.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise ProbeFailure(f"cannot read frozen probe fixture: {error}") from error
    if not isinstance(fixture, dict) or fixture.get("schema") != 1:
        raise ProbeFailure("unsupported or malformed runtime probe fixture")
    if fixture.get("fixture_id") != "runtime-probe-open-loop-v1":
        raise ProbeFailure("runtime probe fixture ID changed")
    cycle_steps = fixture.get("cycle_steps")
    steps = fixture.get("steps")
    repeats = fixture.get("repeats")
    phases = fixture.get("phases")
    if (
        type(cycle_steps) is not int
        or type(steps) is not int
        or type(repeats) is not int
        or cycle_steps != 250
        or steps != 1500
        or repeats != 2
        or steps % cycle_steps != 0
        or not isinstance(phases, list)
    ):
        raise ProbeFailure("invalid dimensions or repeat count in runtime probe fixture")
    cursor = 0
    for phase in phases:
        if not isinstance(phase, dict):
            raise ProbeFailure("runtime probe phase must be an object")
        if type(phase.get("start")) is not int or type(phase.get("end")) is not int:
            raise ProbeFailure("runtime probe phase bounds must be integers")
        if phase["start"] != cursor or phase["end"] <= phase["start"]:
            raise ProbeFailure("runtime probe phases must cover one contiguous cycle")
        for field in ("linear_m_s", "angular_rad_s"):
            if not finite_number(phase.get(field)):
                raise ProbeFailure(f"runtime probe {field} must be finite")
        cursor = phase["end"]
    if cursor != cycle_steps:
        raise ProbeFailure("runtime probe phases do not cover the complete cycle")
    seeds = fixture.get("seeds")
    if (
        seeds != [42, 137, 2027, 4096, 9001]
        or any(type(seed) is not int or not 0 <= seed <= MAX_SAFE_INTEGER for seed in seeds)
        or len(set(seeds)) != 5
    ):
        raise ProbeFailure("runtime probe fixture seeds must remain 42, 137, 2027, 4096, 9001")
    camera = fixture.get("camera")
    if camera != {"width": 96, "height": 72} or fixture.get("dt_s") != 0.02:
        raise ProbeFailure("runtime probe camera and fixed timestep are part of the frozen suite")
    expected_phases = [
        {"start": 0, "end": 100, "linear_m_s": 0.1, "angular_rad_s": 0.0},
        {"start": 100, "end": 150, "linear_m_s": 0.08, "angular_rad_s": 0.3},
        {"start": 150, "end": 200, "linear_m_s": 0.08, "angular_rad_s": -0.3},
        {"start": 200, "end": 250, "linear_m_s": 0.0, "angular_rad_s": 0.0},
    ]
    if phases != expected_phases:
        raise ProbeFailure("runtime probe command phases are part of the frozen suite")
    return fixture


def finite_number(value: Any) -> bool:
    return type(value) in (int, float) and math.isfinite(value)


def command_for_step(step_index: int, fixture: Mapping[str, Any] | None = None) -> dict[str, float]:
    """Return the immutable fixture command selected solely by step index."""
    fixture = fixture or load_fixture()
    if type(step_index) is not int or step_index < 0:
        raise ValueError("step index must be a nonnegative integer")
    phase_index = step_index % fixture["cycle_steps"]
    for phase in fixture["phases"]:
        if phase["start"] <= phase_index < phase["end"]:
            return {
                "linear_m_s": phase["linear_m_s"],
                "angular_rad_s": phase["angular_rad_s"],
            }
    raise ProbeFailure("frozen fixture has no command for an index in its cycle")


def command_digest(fixture: Mapping[str, Any] | None = None) -> str:
    fixture = fixture or load_fixture()
    digest = hashlib.sha256()
    for step_index in range(fixture["steps"]):
        digest.update(canonical_json(command_for_step(step_index, fixture)))
        digest.update(b"\n")
    return digest.hexdigest()


def scaled_camera() -> dict[str, Any]:
    camera = json.loads(CAMERA_DEFAULT_PATH.read_text(encoding="utf-8"))
    width, height = (96, 72)
    horizontal_scale = width / camera["width"]
    vertical_scale = height / camera["height"]
    camera["width"] = width
    camera["height"] = height
    camera["fx"] *= horizontal_scale
    camera["cx"] *= horizontal_scale
    camera["fy"] *= vertical_scale
    camera["cy"] *= vertical_scale
    return camera


class FramedReader:
    """Read an LF JSON header and exactly its declared RGB8 payload bytes."""

    def __init__(self, pipe):
        self._fd = pipe.fileno()
        self._buffer = bytearray()
        self._selector = selectors.DefaultSelector()
        self._selector.register(self._fd, selectors.EVENT_READ)

    def _fill(self, deadline: float) -> None:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise ProtocolFailure("timed out waiting for runtime stdout")
        if not self._selector.select(remaining):
            raise ProtocolFailure("timed out waiting for runtime stdout")
        try:
            chunk = os.read(self._fd, 64 * 1024)
        except OSError as error:
            raise ProtocolFailure(f"cannot read runtime stdout: {error}") from error
        if not chunk:
            raise ProtocolFailure("unexpected EOF in runtime response")
        self._buffer.extend(chunk)

    def _read_header(self, deadline: float) -> bytes:
        while True:
            newline = self._buffer.find(b"\n")
            if newline >= 0:
                if newline + 1 > MAX_HEADER_BYTES:
                    raise ProtocolFailure("runtime response header exceeds the client limit")
                header = bytes(self._buffer[: newline + 1])
                del self._buffer[: newline + 1]
                return header
            if len(self._buffer) > MAX_HEADER_BYTES:
                raise ProtocolFailure("runtime response header exceeds the client limit")
            self._fill(deadline)

    def _read_exactly(self, count: int, deadline: float) -> bytes:
        if type(count) is not int or not 0 <= count <= MAX_FRAME_BYTES:
            raise ProtocolFailure("runtime declared an invalid or oversized RGB8 payload")
        while len(self._buffer) < count:
            self._fill(deadline)
        payload = bytes(self._buffer[:count])
        del self._buffer[:count]
        return payload

    def read_response(self, timeout: float) -> tuple[dict[str, Any], bytes]:
        deadline = time.monotonic() + timeout
        header_bytes = self._read_header(deadline)
        try:
            response = json.loads(header_bytes)
        except (json.JSONDecodeError, UnicodeDecodeError) as error:
            raise ProtocolFailure(f"invalid runtime JSON response header: {error}") from error
        if not isinstance(response, dict):
            raise ProtocolFailure("runtime response header must be a JSON object")
        observation = response.get("observation")
        if observation is None:
            return response, b""
        if not isinstance(observation, dict) or not isinstance(observation.get("camera"), dict):
            raise ProtocolFailure("runtime observation is missing camera framing metadata")
        camera = observation["camera"]
        return response, self._read_exactly(camera.get("bytes"), deadline)


class RuntimeClient:
    """One-request-at-a-time runtime v1 client with bounded reads and diagnostics."""

    def __init__(self, process: subprocess.Popen[bytes], timeout: float = IO_TIMEOUT_SECONDS):
        if process.stdin is None or process.stdout is None or process.stderr is None:
            raise ValueError("runtime process must expose stdin, stdout, and stderr pipes")
        self.process = process
        self.timeout = timeout
        self._reader = FramedReader(process.stdout)
        self._stderr = CappedPipeCollector(process.stderr)
        self._next_id = 0
        self._close_sent = False
        self._finished = False

    @classmethod
    def launch(
        cls,
        command: Sequence[str | os.PathLike[str]],
        timeout: float = IO_TIMEOUT_SECONDS,
    ) -> RuntimeClient:
        try:
            process = subprocess.Popen(
                [str(part) for part in command],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                bufsize=0,
            )
        except OSError as error:
            raise ProbeFailure(f"cannot start simulator executable: {error}") from error
        return cls(process, timeout=timeout)

    def __enter__(self) -> RuntimeClient:
        return self

    def __exit__(self, exc_type, exc_value, traceback) -> bool:
        cleanup_error = None
        if exc_type is None and not self._finished and not self._close_sent:
            try:
                self.close()
            except Exception as error:  # noqa: BLE001 - report cleanup failure after reaping
                cleanup_error = error
        try:
            self._finish()
        except Exception as error:  # noqa: BLE001 - preserve an earlier protocol failure
            if isinstance(exc_value, ProbeFailure):
                exc_value.args = (f"{exc_value}; shutdown: {error}",)
            elif cleanup_error is None:
                cleanup_error = error
            else:
                cleanup_error = ProtocolFailure(f"{cleanup_error}; shutdown: {error}")
        if exc_type is None and cleanup_error is not None:
            raise cleanup_error
        return False

    def exchange_raw(
        self,
        request: Mapping[str, Any],
        *,
        expected_response_id: Any = ...,
    ) -> tuple[dict[str, Any], bytes]:
        if self._finished:
            raise ProtocolFailure("request attempted after runtime shutdown")
        try:
            request_id = request.get("id")
            line = canonical_json(dict(request)) + b"\n"
        except (TypeError, ValueError) as error:
            raise ProtocolFailure(f"cannot encode runtime request: {error}") from error
        if len(line) > 16 * 1024:
            raise ProtocolFailure("request exceeds runtime v1 line limit")
        try:
            self.process.stdin.write(line)
            self.process.stdin.flush()
        except (BrokenPipeError, OSError) as error:
            diagnostic = self._stderr.finish(timeout=0.1)
            suffix = f"; stderr: {diagnostic}" if diagnostic else ""
            raise ProtocolFailure(f"cannot write runtime request: {error}{suffix}") from error
        response, payload = self._reader.read_response(self.timeout)
        expected = request_id if expected_response_id is ... else expected_response_id
        actual_id = response.get("id")
        actual_version = response.get("version")
        if (
            (expected is not None and type(expected) is not int)
            or actual_id != expected
            or (expected is not None and type(actual_id) is not int)
            or (expected is None and actual_id is not None)
            or type(actual_version) is not int
            or actual_version != VERSION
        ):
            raise ProtocolFailure(
                f"unexpected runtime response id/version: id={actual_id!r}, "
                f"version={actual_version!r}, expected_id={expected!r}"
            )
        if type(response.get("ok")) is not bool:
            raise ProtocolFailure("runtime response is missing boolean ok")
        if response["ok"] and response.get("error") is not None:
            raise ProtocolFailure("successful runtime response unexpectedly contains an error")
        if not response["ok"] and payload:
            raise ProtocolFailure("runtime error response unexpectedly carried a frame")
        op = request.get("op")
        has_observation = response.get("observation") is not None
        if response["ok"] and op in ("hello", "close") and has_observation:
            raise ProtocolFailure(f"runtime {op} response unexpectedly carried a frame")
        if response["ok"] and op in ("reset", "observe", "step") and not has_observation:
            raise ProtocolFailure(f"runtime {op} response is missing its observation frame")
        return response, payload

    def exchange(self, op: str, **fields: Any) -> tuple[dict[str, Any], bytes]:
        request_id = self._next_id
        if request_id > MAX_SAFE_INTEGER:
            raise ProtocolFailure("client exhausted safe request IDs")
        self._next_id += 1
        request = {**fields, "id": request_id, "op": op}
        return self.exchange_raw(request)

    def close(self) -> None:
        if self._finished or self._close_sent:
            return
        response, _ = self.exchange("close")
        if not response["ok"]:
            error = response.get("error", {})
            raise ProtocolFailure(
                f"runtime close failed: {error.get('code', 'unknown')}: "
                f"{error.get('message', 'no message')}"
            )
        self._close_sent = True

    def _finish(self) -> None:
        if self._finished:
            return
        process = self.process
        try:
            if process.stdin is not None:
                process.stdin.close()
            try:
                process.wait(timeout=SHUTDOWN_TIMEOUT_SECONDS)
            except subprocess.TimeoutExpired:
                process.kill()
                try:
                    process.wait(timeout=1.0)
                except subprocess.TimeoutExpired as error:
                    raise ProtocolFailure("runtime did not exit after bounded kill") from error
            diagnostic = self._stderr.finish(timeout=2.0)
            if process.returncode != 0:
                suffix = f"; stderr: {diagnostic}" if diagnostic else ""
                raise ProtocolFailure(f"runtime exited with status {process.returncode}{suffix}")
        finally:
            for pipe in (process.stdout, process.stderr):
                if pipe is not None:
                    pipe.close()
            self._reader._selector.close()
            self._finished = True


def require_ok(response: Mapping[str, Any], *, step_index: int | None = None) -> None:
    if not response["ok"]:
        error = response.get("error", {})
        raise ProbeFailure(
            f"unexpected runtime error {error.get('code', 'unknown')}: "
            f"{error.get('message', 'no message')}",
            step_index=step_index,
        )


def check_observation(
    response: Mapping[str, Any],
    rgb: bytes,
    *,
    expected_frame_id: int,
    expected_time_us: int,
    width: int = 96,
    height: int = 72,
    step_index: int | None = None,
) -> Mapping[str, Any]:
    require_ok(response, step_index=step_index)
    observation = response.get("observation")
    if not isinstance(observation, dict):
        raise ProbeFailure("successful response has no observation", step_index=step_index)
    if any(key in observation for key in ("pose", "route", "mask", "ground_truth", "score")):
        raise ProbeFailure("observation exposes evaluator or course state", step_index=step_index)
    frame_id = observation.get("frame_id")
    time_us = observation.get("time_us")
    if type(frame_id) is not int or frame_id != expected_frame_id:
        raise ProbeFailure(
            f"frame_id {frame_id!r} did not match {expected_frame_id}", step_index=step_index
        )
    if type(time_us) is not int or time_us != expected_time_us:
        raise ProbeFailure(
            f"time_us {time_us!r} did not match {expected_time_us}", step_index=step_index
        )
    time_s = observation.get("time_s")
    if not finite_number(time_s) or time_s != time_us / 1_000_000:
        raise ProbeFailure("invalid or inconsistent observation time_s", step_index=step_index)
    camera = observation.get("camera")
    if not isinstance(camera, dict):
        raise ProbeFailure("observation has no camera metadata", step_index=step_index)
    expected_values = {
        "width": width,
        "height": height,
        "format": "RGB8",
        "stride": width * 3,
        "bytes": width * height * 3,
    }
    for key, expected in expected_values.items():
        actual = camera.get(key)
        if actual != expected or (type(expected) is int and type(actual) is not int):
            raise ProbeFailure(
                f"camera {key} {actual!r} did not match {expected!r}", step_index=step_index
            )
    if camera.get("time_s") != time_s:
        raise ProbeFailure("camera and observation timestamps differ", step_index=step_index)
    if len(rgb) != expected_values["bytes"]:
        raise ProbeFailure("RGB8 payload length did not match dimensions", step_index=step_index)
    reflectance = observation.get("reflectance")
    if (
        not isinstance(reflectance, list)
        or len(reflectance) != 5
        or any(not finite_number(value) or not 0.0 <= value <= 1.0 for value in reflectance)
    ):
        raise ProbeFailure(
            "expected five finite normalized reflectance readings", step_index=step_index
        )
    wheel_rates = observation.get("wheel_rad_s")
    if (
        not isinstance(wheel_rates, list)
        or len(wheel_rates) != 2
        or any(not finite_number(value) or abs(value) > 20.0 + 1e-9 for value in wheel_rates)
    ):
        raise ProbeFailure("invalid or unbounded optional wheel rates", step_index=step_index)
    return observation


def add_hash_record(digest, label: str, body: bytes) -> None:
    label_bytes = label.encode("ascii")
    digest.update(len(label_bytes).to_bytes(2, "big"))
    digest.update(label_bytes)
    digest.update(len(body).to_bytes(8, "big"))
    digest.update(body)


def frame_digest_record(digest, observation: Mapping[str, Any], rgb: bytes) -> None:
    add_hash_record(digest, "observation-metadata-json", canonical_json(observation))
    add_hash_record(digest, "packed-rgb8", rgb)


def canonical_layout_key(course: Mapping[str, Any]) -> tuple[int, ...]:
    route = course.get("route")
    if not isinstance(route, list) or not route:
        raise ProbeFailure("generated course is missing a route")
    turns = []
    for tile in route:
        entry = tile.get("entry")
        exit_port = tile.get("exit")
        if type(entry) is not int or type(exit_port) is not int:
            raise ProbeFailure("generated course contains invalid route ports")
        turns.append((exit_port + 4 - entry) % 4)
    mirrored = [4 - turn for turn in turns]
    return min(
        tuple(turns),
        tuple(mirrored),
        tuple(reversed(turns)),
        tuple(reversed(mirrored)),
    )


def layout_fingerprint(layout_key: Sequence[int]) -> str:
    return hashlib.sha256(bytes(layout_key)).hexdigest()


def capped_command(
    command: Sequence[str | os.PathLike[str]],
    *,
    timeout: float,
    cwd: Path | None = None,
) -> tuple[int, str, str]:
    """Run a short CLI command with bounded stdout/stderr retention and timeout."""
    try:
        process = subprocess.Popen(
            [str(part) for part in command],
            cwd=cwd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            bufsize=0,
        )
    except OSError as error:
        raise ProbeFailure(f"cannot start command {command[0]}: {error}") from error
    stdout_collector = CappedPipeCollector(process.stdout)
    stderr_collector = CappedPipeCollector(process.stderr)
    try:
        try:
            process.wait(timeout=timeout)
        except subprocess.TimeoutExpired as error:
            process.kill()
            process.wait(timeout=1.0)
            stderr = stderr_collector.finish()
            suffix = f"; stderr: {stderr}" if stderr else ""
            raise ProbeFailure(f"command timed out after {timeout:.1f}s{suffix}") from error
        stdout = stdout_collector.finish()
        stderr = stderr_collector.finish()
        return process.returncode, stdout, stderr
    finally:
        for pipe in (process.stdout, process.stderr):
            if pipe is not None:
                pipe.close()


def prepare_maps(simulator: Path, work_dir: Path, seeds: Sequence[int], timeout: float) -> dict[int, dict[str, Any]]:
    maps: dict[int, dict[str, Any]] = {}
    seen_keys: dict[tuple[int, ...], int] = {}
    for seed in seeds:
        course_path = work_dir / f"generated-{seed}.json"
        try:
            return_code, stdout, stderr = capped_command(
                [simulator, "generate", "--seed", str(seed), "--out", course_path],
                timeout=timeout,
            )
            if return_code != 0:
                raise ProbeFailure(
                    f"map generation exited with status {return_code}; "
                    f"stdout={stdout!r}; stderr={stderr!r}"
                )
            try:
                course = json.loads(course_path.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError) as error:
                raise ProbeFailure(f"generated course JSON is unreadable: {error}") from error
            if course.get("schema") != 1 or course.get("seed") != seed:
                raise ProbeFailure("generated course has unexpected schema or seed")
            key = canonical_layout_key(course)
            if key in seen_keys:
                raise ProbeFailure(
                    f"frozen seeds {seen_keys[key]} and {seed} have the same canonical layout key"
                )
            seen_keys[key] = seed
            fingerprint = layout_fingerprint(key)

            # Loading the generated JSON in file mode runs Course::validate.
            # The actual smoke run below still uses generated mode and this seed.
            camera = scaled_camera()
            with RuntimeClient.launch(
                [simulator, "runtime", "--course", course_path], timeout=timeout
            ) as client:
                hello, _ = client.exchange("hello", version=VERSION)
                require_ok(hello)
                if hello.get("capabilities", {}).get("scenario") != "file":
                    raise ProbeFailure("course validation did not launch file mode")
                reset, reset_rgb = client.exchange(
                    "reset",
                    seed=seed,
                    scenario="file",
                    camera=camera,
                    sensors={"enabled": True, "encoders": True},
                )
                check_observation(reset, reset_rgb, expected_frame_id=0, expected_time_us=0)
                observe, observe_rgb = client.exchange("observe")
                repeated = check_observation(
                    observe, observe_rgb, expected_frame_id=0, expected_time_us=0
                )
                if repeated != reset["observation"] or observe_rgb != reset_rgb:
                    raise ProbeFailure("file-mode observe was not repeatable")
            maps[seed] = {
                "path": course_path,
                "layout_fingerprint_sha256": fingerprint,
                "course_sha256": hashlib.sha256(course_path.read_bytes()).hexdigest(),
            }
        except ProbeFailure as error:
            error.seed = seed
            if error.failure_stage is None:
                error.failure_stage = "map_generation_or_validation"
            raise
    return maps


def validate_evaluator(path: Path, seed: int, fixture: Mapping[str, Any]) -> None:
    def fail(message: str, record_index: int | None = None) -> None:
        index = 0 if record_index == 0 else (record_index - 1 if record_index is not None else None)
        raise ProbeFailure(message, step_index=index, seed=seed, failure_stage="evaluator_check")

    expected_count = fixture["steps"] + 1
    if path.stat().st_size > expected_count * MAX_EVALUATOR_LINE_BYTES:
        fail(f"seed {seed} evaluator stream exceeded its fixed size bound")
    count = 0
    edge_m = 8 * 0.30
    with path.open("rb") as stream:
        for raw_line in stream:
            if len(raw_line) > MAX_EVALUATOR_LINE_BYTES or not raw_line.endswith(b"\n"):
                fail(f"seed {seed} evaluator stream has an invalid or oversized line", count)
            if count >= expected_count:
                fail(f"seed {seed} evaluator stream has extra records", count)
            try:
                event = json.loads(raw_line)
            except json.JSONDecodeError as error:
                try:
                    fail(f"seed {seed} evaluator stream is invalid JSON", count)
                except ProbeFailure as failure:
                    raise failure from error
            expected_time = count * 20_000
            if event.get("frame_id") != count or event.get("time_us") != expected_time:
                fail(f"seed {seed} evaluator clock mismatch at record {count}", count)
            if count == 0:
                if event.get("op") != "reset" or event.get("seed") != seed:
                    fail(f"seed {seed} evaluator reset record is incorrect", count)
            else:
                expected_command = command_for_step(count - 1, fixture)
                if event.get("command") != expected_command or event.get("dt_s") != 0.02:
                    fail(f"seed {seed} evaluator command mismatch at step {count - 1}", count)
            pose = event.get("pose")
            xy = pose.get("xy_m") if isinstance(pose, dict) else None
            heading = pose.get("heading_rad") if isinstance(pose, dict) else None
            if (
                not isinstance(xy, list)
                or len(xy) != 2
                or any(not finite_number(value) or not 0.0 <= value <= edge_m for value in xy)
                or not finite_number(heading)
                or not -math.pi <= heading <= math.pi
            ):
                fail(f"seed {seed} evaluator pose is invalid at record {count}", count)
            wheel_speeds = event.get("wheel_m_s")
            if (
                not isinstance(wheel_speeds, list)
                or len(wheel_speeds) != 2
                or any(not finite_number(value) or abs(value) > 0.6 + 1e-9 for value in wheel_speeds)
            ):
                fail(f"seed {seed} evaluator wheel speed is invalid at record {count}", count)
            count += 1
    if count != expected_count:
        fail(f"seed {seed} evaluator record count {count} != {expected_count}", count)


def run_episode(
    simulator: Path,
    seed: int,
    run_index: int,
    work_dir: Path,
    fixture: Mapping[str, Any],
    timeout: float,
) -> dict[str, Any]:
    started = time.perf_counter()
    evaluator_path = work_dir / f"evaluator-{seed}-{run_index}.jsonl"
    camera = scaled_camera()
    frame_hash = hashlib.sha256(b"runtime-v1-frame-stream-v1\0")
    trace_hash = hashlib.sha256(b"runtime-v1-controller-trace-v1\0")
    commands_hash = hashlib.sha256()

    with RuntimeClient.launch(
        [simulator, "runtime", "--evaluator-out", evaluator_path], timeout=timeout
    ) as client:
        hello, _ = client.exchange("hello", version=VERSION)
        require_ok(hello)
        capabilities = hello.get("capabilities")
        if not isinstance(capabilities, dict) or capabilities.get("scenario") != "generated":
            raise ProbeFailure(f"seed {seed} runtime was not in generated mode")
        if capabilities.get("min_dt_us") != 1000 or capabilities.get("max_dt_us") != 100000:
            raise ProbeFailure(f"seed {seed} runtime advertised unexpected timestep limits")

        reset_request = {
            "op": "reset",
            "seed": seed,
            "scenario": "generated",
            "camera": camera,
            "sensors": {"enabled": True, "encoders": True},
        }
        reset, reset_rgb = client.exchange(
            "reset",
            seed=seed,
            scenario="generated",
            camera=camera,
            sensors={"enabled": True, "encoders": True},
        )
        reset_observation = check_observation(
            reset, reset_rgb, expected_frame_id=0, expected_time_us=0
        )
        sensor_config = reset.get("sensors")
        positions = sensor_config.get("positions_m") if isinstance(sensor_config, dict) else None
        if (
            not isinstance(sensor_config, dict)
            or sensor_config.get("enabled") is not True
            or sensor_config.get("encoders") is not True
            or not isinstance(positions, list)
            or len(positions) != 5
        ):
            raise ProbeFailure(f"seed {seed} reset did not confirm five reflectance sensors and wheel rates")
        add_hash_record(trace_hash, "request-json", canonical_json({**reset_request, "id": 1}))
        add_hash_record(trace_hash, "effective-sensor-config-json", canonical_json(sensor_config))
        frame_digest_record(frame_hash, reset_observation, reset_rgb)
        frame_digest_record(trace_hash, reset_observation, reset_rgb)

        observe_request_id = 2
        observe, observe_rgb = client.exchange("observe")
        repeated_observation = check_observation(
            observe, observe_rgb, expected_frame_id=0, expected_time_us=0
        )
        if repeated_observation != reset_observation or observe_rgb != reset_rgb:
            raise ProbeFailure(f"seed {seed} observe changed the reset frame")
        add_hash_record(
            trace_hash,
            "request-json",
            canonical_json({"id": observe_request_id, "op": "observe"}),
        )
        frame_digest_record(frame_hash, repeated_observation, observe_rgb)
        frame_digest_record(trace_hash, repeated_observation, observe_rgb)

        for step_index in range(fixture["steps"]):
            command = command_for_step(step_index, fixture)
            command_bytes = canonical_json(command)
            commands_hash.update(command_bytes)
            commands_hash.update(b"\n")
            try:
                response, rgb = client.exchange(
                    "step", command=command, dt_s=fixture["dt_s"]
                )
                observation = check_observation(
                    response,
                    rgb,
                    expected_frame_id=step_index + 1,
                    expected_time_us=(step_index + 1) * 20_000,
                    step_index=step_index,
                )
            except ProbeFailure as error:
                if error.step_index is None:
                    error.step_index = step_index
                raise
            request = {
                "id": step_index + 3,
                "op": "step",
                "command": command,
                "dt_s": fixture["dt_s"],
            }
            add_hash_record(trace_hash, "request-json", canonical_json(request))
            frame_digest_record(frame_hash, observation, rgb)
            frame_digest_record(trace_hash, observation, rgb)

        if commands_hash.hexdigest() != fixture["commands_sha256"]:
            raise ProbeFailure("runtime step sequence digest differs from the frozen fixture")
        final_time = fixture["steps"] * 20_000
        if final_time != 30_000_000:
            raise ProbeFailure(f"frozen fixture ended at {final_time}us instead of 30000000us")
        final_observation = observation
        final_rgb = rgb
        try:
            final_observe, final_observe_rgb = client.exchange("observe")
            repeated_final = check_observation(
                final_observe,
                final_observe_rgb,
                expected_frame_id=fixture["steps"],
                expected_time_us=final_time,
            )
            if repeated_final != final_observation or final_observe_rgb != final_rgb:
                raise ProbeFailure("observe changed the final successful step frame")
        except ProbeFailure as error:
            if error.step_index is None:
                error.step_index = fixture["steps"] - 1
            raise
        add_hash_record(
            trace_hash,
            "request-json",
            canonical_json({"id": fixture["steps"] + 3, "op": "observe"}),
        )
        frame_digest_record(frame_hash, repeated_final, final_observe_rgb)
        frame_digest_record(trace_hash, repeated_final, final_observe_rgb)
        client.close()

    validate_evaluator(evaluator_path, seed, fixture)
    return {
        "seed": seed,
        "run_index": run_index,
        "scenario": "generated",
        "layout_fingerprint_sha256": None,
        "accepted_steps": fixture["steps"],
        "final_frame_id": fixture["steps"],
        "final_time_us": fixture["steps"] * 20_000,
        "commands_sha256": commands_hash.hexdigest(),
        "frame_stream_sha256": frame_hash.hexdigest(),
        "controller_trace_sha256": trace_hash.hexdigest(),
        "evaluator_records_checked": fixture["steps"] + 1,
        "elapsed_s": round(time.perf_counter() - started, 3),
    }


def run_suite(simulator: Path, timeout: float) -> dict[str, Any]:
    fixture = load_fixture()
    actual_command_digest = command_digest(fixture)
    if actual_command_digest != fixture.get("commands_sha256"):
        raise ProbeFailure(
            f"frozen command digest mismatch: calculated {actual_command_digest}, "
            f"fixture records {fixture.get('commands_sha256')}"
        )
    build_pin = os.environ.get("ATHEBLUES_GENERATOR_COMMIT", "unprovided")
    simulator_sha256 = hashlib.sha256()
    with simulator.open("rb") as binary:
        for block in iter(lambda: binary.read(1024 * 1024), b""):
            simulator_sha256.update(block)

    total_started = time.perf_counter()
    summaries: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix="atheblues-runtime-probe-") as temporary:
        work_dir = Path(temporary)
        try:
            maps = prepare_maps(simulator, work_dir, fixture["seeds"], timeout)
        except ProbeFailure as error:
            error.simulator_sha256 = simulator_sha256.hexdigest()
            raise
        for seed in fixture["seeds"]:
            previous = None
            seed_runs = []
            for run_index in range(fixture["repeats"]):
                try:
                    current = run_episode(
                        simulator, seed, run_index, work_dir, fixture, timeout
                    )
                except ProbeFailure as error:
                    raise ProbeFailure(
                        str(error),
                        step_index=error.step_index,
                        seed=seed,
                        failure_stage=error.failure_stage or "runtime_protocol_or_evaluator",
                        run_index=run_index,
                        simulator_sha256=simulator_sha256.hexdigest(),
                    ) from error
                current["layout_fingerprint_sha256"] = maps[seed]["layout_fingerprint_sha256"]
                current["build_pin"] = build_pin
                current["simulator_sha256"] = simulator_sha256.hexdigest()
                if previous is not None:
                    compared = (
                        "commands_sha256",
                        "frame_stream_sha256",
                        "controller_trace_sha256",
                    )
                    current["repeat_matches"] = all(
                        current[field] == previous[field] for field in compared
                    )
                    if not current["repeat_matches"]:
                        raise ProbeFailure(
                            "same-build repeat hashes differed: "
                            + json.dumps(
                                {
                                    "previous": {field: previous[field] for field in compared},
                                    "current": {field: current[field] for field in compared},
                                },
                                sort_keys=True,
                            ),
                            seed=seed,
                            failure_stage="repeatability",
                            run_index=run_index,
                            simulator_sha256=simulator_sha256.hexdigest(),
                        )
                else:
                    current["repeat_matches"] = None
                seed_runs.append(current)
                previous = current
            summaries.extend(seed_runs)

    return {
        "fixture_id": fixture["fixture_id"],
        "fixture_schema": fixture["schema"],
        "build_pin": build_pin,
        "simulator_sha256": simulator_sha256.hexdigest(),
        "seeds": fixture["seeds"],
        "distinct_layouts": len(
            {summary["layout_fingerprint_sha256"] for summary in summaries}
        ),
        "steps_per_seed": fixture["steps"],
        "simulated_us_per_run": fixture["steps"] * 20_000,
        "primary_accepted_steps": fixture["steps"] * len(fixture["seeds"]),
        "repeatability_accepted_steps": fixture["steps"]
        * len(fixture["seeds"])
        * (fixture["repeats"] - 1),
        "total_successful_steps": fixture["steps"] * len(fixture["seeds"]) * fixture["repeats"],
        "command_fixture_sha256": actual_command_digest,
        "hash_comparison_scope": "repeat runs of the same executable, architecture, seed, settings, and renderer build only",
        "runs": summaries,
        "elapsed_s": round(time.perf_counter() - total_started, 3),
    }


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--simulator",
        type=Path,
        default=Path("target/release/atheblues-simulator"),
        help="release simulator executable",
    )
    parser.add_argument(
        "--timeout-seconds",
        type=float,
        default=IO_TIMEOUT_SECONDS,
        help="bounded per-request and short-CLI timeout; not an FPS gate",
    )
    parser.add_argument("--summary-out", type=Path, help="optional path for the compact JSON report")
    args = parser.parse_args(argv)
    if args.timeout_seconds <= 0 or not math.isfinite(args.timeout_seconds):
        parser.error("--timeout-seconds must be a positive finite number")
    if not args.simulator.is_file():
        parser.error(f"simulator executable does not exist: {args.simulator}")
    if not os.access(args.simulator, os.X_OK):
        parser.error(f"simulator executable is not executable: {args.simulator}")
    try:
        report = run_suite(args.simulator, args.timeout_seconds)
    except ProbeFailure as error:
        detail = {
            "failure_step": error.step_index,
            "failure": str(error),
            "build_pin": os.environ.get("ATHEBLUES_GENERATOR_COMMIT", "unprovided"),
        }
        if error.failure_stage == "runtime_protocol_or_evaluator":
            detail["protocol_error"] = str(error)
        if error.seed is not None:
            detail["seed"] = error.seed
        if error.run_index is not None:
            detail["run_index"] = error.run_index
        if error.simulator_sha256 is not None:
            detail["simulator_sha256"] = error.simulator_sha256
        if error.failure_stage is not None:
            detail["failure_stage"] = error.failure_stage
        print(json.dumps({"status": "failed", **detail}, sort_keys=True), file=sys.stderr)
        return 1
    report["status"] = "passed"
    serialized = json.dumps(report, sort_keys=True, separators=(",", ":"))
    print(serialized)
    if args.summary_out is not None:
        args.summary_out.parent.mkdir(parents=True, exist_ok=True)
        with args.summary_out.open("x", encoding="utf-8") as output:
            output.write(serialized + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
