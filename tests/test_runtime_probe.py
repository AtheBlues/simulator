# SPDX-License-Identifier: AGPL-3.0-only
"""Unit framing checks and isolated runtime v1 protocol fault tests."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).parent))
import runtime_probe as probe  # noqa: E402


class FixtureTests(unittest.TestCase):
    def test_open_loop_fixture_count_boundaries_and_digest_are_frozen(self):
        fixture = probe.load_fixture()
        self.assertEqual(fixture["steps"], 1500)
        self.assertEqual(fixture["cycle_steps"], 250)
        self.assertEqual(fixture["steps"] // fixture["cycle_steps"], 6)
        self.assertEqual(fixture["repeats"], 2)
        self.assertEqual(fixture["dt_s"], 0.02)
        self.assertEqual(fixture["camera"], {"width": 96, "height": 72})
        self.assertEqual(fixture["seeds"], [42, 137, 2027, 4096, 9001])
        self.assertEqual(probe.command_for_step(0, fixture), {"linear_m_s": 0.1, "angular_rad_s": 0.0})
        self.assertEqual(probe.command_for_step(99, fixture), {"linear_m_s": 0.1, "angular_rad_s": 0.0})
        self.assertEqual(probe.command_for_step(100, fixture), {"linear_m_s": 0.08, "angular_rad_s": 0.3})
        self.assertEqual(probe.command_for_step(150, fixture), {"linear_m_s": 0.08, "angular_rad_s": -0.3})
        self.assertEqual(probe.command_for_step(200, fixture), {"linear_m_s": 0.0, "angular_rad_s": 0.0})
        self.assertEqual(probe.command_for_step(250, fixture), probe.command_for_step(0, fixture))
        self.assertEqual(
            probe.command_digest(fixture),
            "23e68289dd336a697da336d79db9d66653bb36f0df78d2a3e7ceb10042af3c7a",
        )
        self.assertEqual(probe.command_digest(fixture), fixture["commands_sha256"])

    def test_layout_fingerprint_uses_signed_turn_canonicalization(self):
        course = {
            "route": [
                {"entry": 0, "exit": 2},
                {"entry": 2, "exit": 3},
                {"entry": 1, "exit": 3},
            ]
        }
        mirrored = {
            "route": [
                {"entry": 0, "exit": 2},
                {"entry": 1, "exit": 0},
                {"entry": 3, "exit": 1},
            ]
        }
        # Reflection changes signed turns; the full route key keeps it grouped.
        key = probe.canonical_layout_key(course)
        self.assertEqual(len(probe.layout_fingerprint(key)), 64)
        self.assertEqual(probe.canonical_layout_key(course), key)
        self.assertEqual(probe.canonical_layout_key(mirrored), key)


class FramingTests(unittest.TestCase):
    def test_reader_consumes_exact_binary_payload_with_line_bytes(self):
        payload = b"\x00\n\r\xffRGB\n\x00"
        response = {
            "id": 4,
            "version": 1,
            "ok": True,
            "observation": {"camera": {"bytes": len(payload)}},
        }
        read_fd, write_fd = os.pipe()
        try:
            os.write(write_fd, json.dumps(response, separators=(",", ":")).encode() + b"\n" + payload)
            os.close(write_fd)
            write_fd = -1
            pipe = os.fdopen(read_fd, "rb", buffering=0)
            reader = probe.FramedReader(pipe)
            header, received = reader.read_response(0.5)
            self.assertEqual(header, response)
            self.assertEqual(received, payload)
            reader._selector.close()
            pipe.close()
        finally:
            if write_fd >= 0:
                os.close(write_fd)

    def test_response_requires_integer_ids_version_and_no_hello_frame(self):
        cases = [
            ({"id": True, "version": 1, "ok": True}, b""),
            ({"id": 0.0, "version": 1, "ok": True}, b""),
            ({"id": 0, "version": True, "ok": True}, b""),
            ({"id": 0, "version": 1.0, "ok": True}, b""),
            (
                {
                    "id": 0,
                    "version": 1,
                    "ok": True,
                    "observation": {"camera": {"bytes": 1}},
                },
                b"x",
            ),
        ]
        for response, payload in cases:
            with self.subTest(response=response), tempfile.TemporaryDirectory() as temporary:
                fake = Path(temporary) / "bad_header_simulator.py"
                wire = json.dumps(response, separators=(",", ":")).encode() + b"\n" + payload
                fake.write_text(
                    "import sys\n"
                    "sys.stdin.buffer.readline()\n"
                    f"sys.stdout.buffer.write({wire!r})\n"
                    "sys.stdout.buffer.flush()\n",
                    encoding="utf-8",
                )
                with self.assertRaises(probe.ProtocolFailure):
                    with probe.RuntimeClient.launch([sys.executable, fake], timeout=0.5) as client:
                        client.exchange("hello", version=1)

    def test_deliberately_corrupted_step_response_id_fails(self):
        with tempfile.TemporaryDirectory(prefix="runtime-probe-bad-id-") as temporary:
            fake = Path(temporary) / "corrupt_step_id.py"
            fake.write_text(
                "import json, sys\n"
                "for line in sys.stdin.buffer:\n"
                "    request = json.loads(line)\n"
                "    op = request['op']\n"
                "    response_id = request['id'] + (1 if op == 'step' else 0)\n"
                "    response = {'id': response_id, 'version': 1, 'ok': True}\n"
                "    if op in ('reset', 'step'):\n"
                "        response['observation'] = {'camera': {'width': 8, 'height': 8, "
                "'format': 'RGB8', 'stride': 24, 'bytes': 192}}\n"
                "    sys.stdout.buffer.write(json.dumps(response).encode() + b'\\n')\n"
                "    if op in ('reset', 'step'):\n"
                "        sys.stdout.buffer.write(b'\\x00' * 192)\n"
                "    sys.stdout.buffer.flush()\n",
                encoding="utf-8",
            )
            with self.assertRaisesRegex(probe.ProtocolFailure, "response id/version"):
                with probe.RuntimeClient.launch([sys.executable, fake], timeout=0.5) as client:
                    client.exchange("hello", version=1)
                    client.exchange("reset", seed=42)
                    client.exchange(
                        "step",
                        command={"linear_m_s": 0.1, "angular_rad_s": 0.0},
                        dt_s=0.02,
                    )

    def test_request_timeout_is_bounded_and_surfaces_as_failure(self):
        with tempfile.TemporaryDirectory(prefix="runtime-probe-timeout-") as temporary:
            fake = Path(temporary) / "stalled_simulator.py"
            fake.write_text(
                "import sys, time\n"
                "sys.stdin.buffer.readline()\n"
                "time.sleep(0.5)\n",
                encoding="utf-8",
            )
            with self.assertRaisesRegex(probe.ProtocolFailure, "timed out"):
                with probe.RuntimeClient.launch([sys.executable, fake], timeout=0.1) as client:
                    client.exchange("hello", version=1)

    def test_nonzero_exit_reports_bounded_stderr(self):
        with tempfile.TemporaryDirectory(prefix="runtime-probe-exit-") as temporary:
            fake = Path(temporary) / "bad_exit_simulator.py"
            fake.write_text(
                "import json, sys\n"
                "request = json.loads(sys.stdin.buffer.readline())\n"
                "response = {'id': request['id'], 'version': 1, 'ok': True}\n"
                "sys.stdout.buffer.write(json.dumps(response).encode() + b'\\n')\n"
                "sys.stdout.buffer.flush()\n"
                "sys.stderr.buffer.write(b'e' * 40000)\n"
                "sys.stderr.buffer.flush()\n"
                "sys.exit(7)\n",
                encoding="utf-8",
            )
            with self.assertRaisesRegex(
                probe.ProtocolFailure, "runtime exited with status 7.*diagnostic output truncated"
            ):
                with probe.RuntimeClient.launch([sys.executable, fake], timeout=0.5) as client:
                    response, _ = client.exchange("hello", version=1)
                    self.assertTrue(response["ok"])

    def test_truncated_rgb_payload_is_a_protocol_failure(self):
        with tempfile.TemporaryDirectory(prefix="runtime-probe-truncated-") as temporary:
            fake = Path(temporary) / "truncated_simulator.py"
            fake.write_text(
                "import json, sys\n"
                "sys.stdin.buffer.readline()\n"
                "response = {'id': 0, 'version': 1, 'ok': True, 'observation': "
                "{'camera': {'width': 8, 'height': 8, 'format': 'RGB8', 'stride': 24, 'bytes': 192}}}\n"
                "sys.stdout.buffer.write(json.dumps(response).encode() + b'\\n' + b'\\x00' * 7)\n"
                "sys.stdout.buffer.flush()\n",
                encoding="utf-8",
            )
            with self.assertRaises(probe.ProtocolFailure):
                with probe.RuntimeClient.launch([sys.executable, fake], timeout=0.5) as client:
                    client.exchange("hello", version=1)


SIMULATOR = os.environ.get("ATHEBLUES_SIMULATOR")
RUNTIME_TESTS_ENABLED = SIMULATOR is not None and Path(SIMULATOR).is_file()


@unittest.skipUnless(RUNTIME_TESTS_ENABLED, "set ATHEBLUES_SIMULATOR to run executable protocol checks")
class RuntimeProtocolTests(unittest.TestCase):
    def launch(self):
        return probe.RuntimeClient.launch([SIMULATOR, "runtime"])

    def small_reset(self, client, seed=42):
        return client.exchange(
            "reset",
            seed=seed,
            scenario="generated",
            camera=probe.scaled_camera(),
            sensors={"enabled": True, "encoders": True},
        )

    def test_missing_handshake_is_rejected_without_hiding_later_requests(self):
        with self.launch() as client:
            response, payload = client.exchange("reset", seed=42, scenario="generated")
            self.assertFalse(response["ok"])
            self.assertEqual(response["error"]["code"], "hello_required")
            self.assertEqual(payload, b"")
            hello, _ = client.exchange("hello", version=1)
            self.assertTrue(hello["ok"])
            reset, rgb = self.small_reset(client)
            probe.check_observation(reset, rgb, expected_frame_id=0, expected_time_us=0)

    def test_invalid_step_and_ids_fail_without_advancing_or_closing_runtime(self):
        with self.launch() as client:
            hello, _ = client.exchange("hello", version=1)
            self.assertTrue(hello["ok"])
            reset, reset_rgb = self.small_reset(client)
            initial = reset["observation"]
            bad_step, payload = client.exchange(
                "step", command={"linear_m_s": 0.1, "angular_rad_s": 0.0}, dt_s=0.0005
            )
            self.assertFalse(bad_step["ok"])
            self.assertEqual(bad_step["error"]["code"], "invalid_step")
            self.assertEqual(payload, b"")
            observed, observed_rgb = client.exchange("observe")
            self.assertEqual(observed["observation"], initial)
            self.assertEqual(observed_rgb, reset_rgb)

            stale, payload = client.exchange_raw(
                {"id": 3, "op": "observe"}, expected_response_id=3
            )
            self.assertFalse(stale["ok"])
            self.assertEqual(stale["error"]["code"], "stale_id")
            self.assertEqual(payload, b"")
            malformed, payload = client.exchange_raw(
                {"id": -1, "op": "close"}, expected_response_id=None
            )
            self.assertFalse(malformed["ok"])
            self.assertEqual(malformed["error"]["code"], "invalid_request")
            self.assertEqual(payload, b"")

    def test_stop_and_reset_restore_deterministic_initial_frame(self):
        with self.launch() as client:
            hello, _ = client.exchange("hello", version=1)
            self.assertTrue(hello["ok"])
            first_reset, first_rgb = self.small_reset(client)
            first = probe.check_observation(
                first_reset, first_rgb, expected_frame_id=0, expected_time_us=0
            )
            moving = None
            for index in range(30):
                moving_response, moving_rgb = client.exchange(
                    "step",
                    command={"linear_m_s": 0.1, "angular_rad_s": 0.0},
                    dt_s=0.02,
                )
                moving = probe.check_observation(
                    moving_response,
                    moving_rgb,
                    expected_frame_id=index + 1,
                    expected_time_us=(index + 1) * 20_000,
                )
            self.assertGreater(max(abs(rate) for rate in moving["wheel_rad_s"]), 0.0)
            stopped = None
            for index in range(40):
                stop_response, stop_rgb = client.exchange(
                    "step",
                    command={"linear_m_s": 0.0, "angular_rad_s": 0.0, "stop": True},
                    dt_s=0.02,
                )
                stopped = probe.check_observation(
                    stop_response,
                    stop_rgb,
                    expected_frame_id=31 + index,
                    expected_time_us=(31 + index) * 20_000,
                )
            self.assertLess(max(abs(rate) for rate in stopped["wheel_rad_s"]), 1e-4)
            reset_again, rgb_again = self.small_reset(client)
            repeated = probe.check_observation(
                reset_again, rgb_again, expected_frame_id=0, expected_time_us=0
            )
            self.assertEqual(repeated, first)
            self.assertEqual(rgb_again, first_rgb)

    def test_default_resolution_frame_uses_full_rgb8_length(self):
        with self.launch() as client:
            hello, _ = client.exchange("hello", version=1)
            self.assertTrue(hello["ok"])
            reset, rgb = client.exchange(
                "reset",
                seed=42,
                scenario="generated",
                sensors={"enabled": True, "encoders": True},
            )
            observation = probe.check_observation(
                reset,
                rgb,
                expected_frame_id=0,
                expected_time_us=0,
                width=320,
                height=240,
            )
            self.assertEqual(len(rgb), 230_400)
            observed, observed_rgb = client.exchange("observe")
            self.assertEqual(observed["observation"], observation)
            self.assertEqual(observed_rgb, rgb)


if __name__ == "__main__":
    unittest.main()
