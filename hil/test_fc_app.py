#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests fuer hil/fc_app.py (T-445). Mocks plus bf-sitl."""

import os
import socket
import subprocess
import sys
import tempfile
import time
import json
import struct
from datetime import datetime, timezone
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "spec" / "tools"))

import fc_app
import fcio


def _free_port():
    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def _close_link(link):
    if getattr(link, "sock", None) is not None:
        link.sock.close()
    elif getattr(link, "ser", None) is not None:
        link.ser.close()


def _sitl_binary():
    root = Path(__file__).resolve().parent.parent
    base = os.environ.get("CARGO_TARGET_DIR", str(root / "target"))
    return Path(base) / "debug" / "bf-sitl"


def _pstring(text):
    data = text.encode("ascii")
    return bytes([len(data)]) + data


def _board_info(short, texts, byte6=0, byte7=1):
    return (
        short.encode("ascii")
        + bytes([0, 0, byte6, byte7])
        + b"".join(_pstring(t) for t in texts)
        # Rest wie auf der echten Black Pill mit dem C-Original gelesen:
        # Signatur, MCU-Typ, Konfigurationszustand, Gyrorate, Probleme, Geraete.
        + bytes(32) + bytes.fromhex("fe00e803010000000000")
    )


class MockLink:
    """Mock-Link mit MSP-Antworten und CLI-Queue."""

    def __init__(self, factory):
        self.factory = factory
        self.queue = []
        self.closed = False

    def request(self, cmd, payload=b"", timeout=1.5):
        if cmd == 1:
            return (True, b"\x00\x01\x31")
        if cmd == 2:
            return (True, b"BTFL")
        if cmd == 3:
            return (True, b"\x1a\x0c\x02\x00")
        if cmd == 4:
            return (True, self.factory.msp4_payload)
        if cmd == 160:
            return (True, bytes(range(12)))
        if cmd == 68:
            return (True, b"")
        return (False, b"")

    def send(self, data):
        if data == b"#":
            self.queue.append(b"\r\nEntering CLI Mode, type 'exit' to reboot, or 'help'\r\n# ")
            return
        text = data.decode("utf-8", "replace").strip()
        if text.startswith("get "):
            name = text.split()[1]
            value = self.factory.state.get(name, "0")
            self.queue.append(f"\r\n{name} = {value}\r\n# ".encode())
        elif text.startswith("set "):
            if not self.factory.forget:
                parts = text.split("=", 1)
                self.factory.state[parts[0].split()[1].strip()] = parts[1].strip()
            self.queue.append(b"\r\n# ")
        elif text == "version":
            short = self.factory.board[5:]
            self.queue.append(
                f"\r\n# Betaflight / {self.factory.board} ({short}) 2026.12.2\r\n# ".encode()
            )
        elif text == "exit noreboot":
            self.queue.append(b"\r\n# leaving CLI mode, no reboot\r\n# ")
        elif text == "exit":
            self.queue.append(b"\r\n# leaving CLI mode, unsaved changes lost\r\n")
        elif text == "bl":
            self.queue.append(b"\r\n# ")
        elif text == "save":
            self.queue.append(b"\r\n# ")
        else:
            self.queue.append(b"\r\n# ")

    def recv(self):
        if self.queue:
            return self.queue.pop(0)
        return b""

    def close(self):
        self.closed = True


class MockFactory:
    def __init__(self, board="STM32F411", msp4_payload=None, forget=False):
        self.board = board
        self.state = {
            "failsafe_delay": "15",
            "failsafe_landing_time": "60",
            "failsafe_throttle": "1000",
            "failsafe_switch_mode": "STAGE1",
            "failsafe_throttle_low_delay": "100",
            "failsafe_procedure": "DROP",
            "failsafe_recovery_delay": "5",
            "imu_dcm_kp": "2500",
            "imu_dcm_ki": "0",
            "small_angle": "25",
            "imu_process_denom": "2",
            "deadband": "0",
            "yaw_deadband": "0",
            "auto_disarm_delay": "5",
            "3d_deadband_low": "1406",
            "3d_deadband_high": "1514",
            "3d_neutral": "1460",
            "3d_limit_low": "1000",
            "3d_limit_high": "2000",
            "stats_total_flights": "0",
        }
        self.forget = forget
        if msp4_payload is None:
            texts = [board, "BLACKPILLF411" if board == "STM32F411" else "F405", "CUST"]
            msp4_payload = _board_info(board[5:], texts)
        self.msp4_payload = msp4_payload
        self.connect_calls = 0
        self.fail_connect_calls = set()

    def connect(self):
        self.connect_calls += 1
        if self.connect_calls in self.fail_connect_calls:
            raise ConnectionError("mock: Verbindung fehlgeschlagen")
        return MockLink(self)


class ClockLink:
    """Mock-Link fuer clock: uptime_ms aus einer Firmware-Uhr."""

    def __init__(self, factory):
        self.factory = factory
        self.queue = []
        self.buf = bytearray()

    def request(self, cmd, payload=b"", timeout=1.5):
        if cmd == 1:
            return (True, b"\x00\x01\x31")
        return (False, b"")

    def send(self, data):
        if data == b"#":
            self.queue.append(b"\r\nEntering CLI Mode, type 'exit' to reboot, or 'help'\r\n# ")
        elif data == b"uptime_ms\n":
            value = int(self.factory.fw_now % (2 ** 32))
            self.queue.append(f"\r\nuptime_ms = {value}\r\n\r\n# ".encode())
        elif data == b"exit noreboot\n":
            self.queue.append(b"\r\n# leaving CLI mode, no reboot\r\n# ")
        else:
            self.queue.append(b"\r\n# ")

    def recv(self):
        if self.queue:
            return self.queue.pop(0)
        return b""

    def close(self):
        pass


class RtcLink:
    """Mock des C-Originals: MSP_SET_RTC und MSP_RTC aus der Firmware-Uhr."""

    def __init__(self, clock):
        self.clock = clock
        self.base = None

    def request(self, cmd, payload=b"", timeout=1.5):
        if cmd == 1:
            return (True, b"\x00\x01\x31")
        if cmd == 246:
            secs, millis = struct.unpack("<IH", payload)
            self.base = secs * 1000 + millis - int(self.clock.fw_now)
            return (True, b"")
        if cmd == 247:
            ms = self.base + int(self.clock.fw_now)
            d = datetime.fromtimestamp(ms // 1000, timezone.utc)
            return (True, struct.pack("<HBBBBBH", d.year, d.month, d.day, d.hour,
                                      d.minute, d.second, ms % 1000))
        return (False, b"")

    def close(self):
        pass


class ClockReferenceTests(unittest.TestCase):
    def test_c_clock_measures_board_rate(self):
        clock = FakeClock(rate=0.99925)
        with mock.patch("time.monotonic", clock.monotonic), \
             mock.patch("time.sleep", clock.sleep):
            data = fc_app.run_clock_c(lambda: RtcLink(clock), seconds=60, runs=2)
        self.assertAlmostEqual(data["mean"], -0.075, delta=0.004)
        self.assertTrue(data["passed"])

    def test_c_clock_without_quartz_is_no_reference(self):
        clock = FakeClock(rate=1.01)
        with mock.patch("time.monotonic", clock.monotonic), \
             mock.patch("time.sleep", clock.sleep):
            data = fc_app.run_clock_c(lambda: RtcLink(clock), seconds=60, runs=1)
        self.assertFalse(data["passed"])

    def test_judge_limits(self):
        for mean, ref, ok in ((-0.0766, -0.074, True), (-0.0766, None, False),
                              (0.0, -0.074, False), (-0.095, -0.074, False),
                              (-0.093, -0.074, True), (0.049, None, True)):
            self.assertEqual(fc_app._judge_clock([mean], ref)["passed"], ok, (mean, ref))

    def test_reference_must_match_board_and_firmware(self):
        good = {"firmware": "c", "board": "STM32F405", "command": "clock", "mean": -0.07}
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "c.json"
            path.write_text(json.dumps(good))
            self.assertEqual(fc_app.load_clock_reference(path, "STM32F405"), -0.07)
            for bad in ({"firmware": "rust"}, {"board": "STM32F411"}, {"command": "ident"}):
                path.write_text(json.dumps({**good, **bad}))
                with self.assertRaises(fc_app.SetupDefect):
                    fc_app.load_clock_reference(path, "STM32F405")
            with self.assertRaises(fc_app.SetupDefect):
                fc_app.load_clock_reference(Path(tmp) / "fehlt.json", "STM32F405")


class FakeClock:
    """Simulierte Zeit: sleep schaltet PC- und Firmware-Uhr."""

    def __init__(self, rate=1.0, fw_offset=0.0):
        self.pc = 0.0
        self.rate = rate
        self.fw_offset = fw_offset
        self.fw_now = fw_offset

    def monotonic(self):
        return self.pc

    def sleep(self, seconds):
        self.pc += seconds
        self.fw_now += seconds * self.rate * 1000.0  # Firmware-Uhr in ms


class IdentMockTests(unittest.TestCase):
    def test_msp4_f411_ok(self):
        factory = MockFactory()
        data = fc_app.run_ident(factory.connect, "STM32F411", False)
        self.assertEqual(data["count"], 0)
        self.assertTrue(data["passed"])

    def test_msp4_f405_ok(self):
        payload = _board_info("F405", ["STM32F405", "anything", "x"], byte6=3)
        factory = MockFactory(board="STM32F405", msp4_payload=payload)
        data = fc_app.run_ident(factory.connect, "STM32F405", False)
        self.assertEqual(data["count"], 0)
        self.assertTrue(data["passed"])

    def test_msp4_wrong_board_name(self):
        payload = _board_info("F411", ["STM32F405", "BLACKPILLF411", "CUST"])
        factory = MockFactory(msp4_payload=payload)
        data = fc_app.run_ident(factory.connect, "STM32F411", False)
        self.assertGreaterEqual(data["count"], 1)

    def test_msp4_truncated(self):
        payload = b"F411\x00\x00\x00\x01\x09STM32F41"
        factory = MockFactory(msp4_payload=payload)
        data = fc_app.run_ident(factory.connect, "STM32F411", False)
        self.assertGreaterEqual(data["count"], 1)

    def test_small_angle_deviation(self):
        factory = MockFactory()
        factory.state["small_angle"] = "30"
        data = fc_app.run_ident(factory.connect, "STM32F411", False)
        self.assertEqual(data["count"], 1)


class SitlTests(unittest.TestCase):
    def setUp(self):
        self.tmpdir = tempfile.mkdtemp(prefix="fc_app_")
        self.port = _free_port()
        self.process = subprocess.Popen(
            [_sitl_binary(), "--port", str(self.port),
             "--eeprom", str(Path(self.tmpdir) / "eeprom.bin")],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        self.addCleanup(self._stop)

    def _stop(self):
        self.process.terminate()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()

    def _wait_ready(self):
        deadline = time.monotonic() + 5.0
        while time.monotonic() < deadline:
            try:
                sock = socket.create_connection(("127.0.0.1", self.port), timeout=0.2)
                sock.close()
                return
            except OSError:
                time.sleep(0.1)
        self.fail("bf-sitl nicht erreichbar")

    def _cli(self, commands):
        link = fcio.Link(f"127.0.0.1:{self.port}")
        link.send(b"#")
        fc_app._read_until_quiet(link)
        for cmd in commands:
            link.send(cmd.encode() + b"\n")
            fc_app._read_until_quiet(link)
        link.send(b"exit noreboot\n")
        fc_app._read_until_quiet(link)
        _close_link(link)

    def test_ident_fresh(self):
        self._wait_ready()
        rc = fc_app.main(["ident", "--target", f"127.0.0.1:{self.port}"])
        self.assertEqual(rc, 0)

    def test_ident_after_small_angle(self):
        self._wait_ready()
        self._cli(["set small_angle = 30"])
        rc = fc_app.main(["ident", "--target", f"127.0.0.1:{self.port}"])
        self.assertEqual(rc, 1)

    def test_config(self):
        self._wait_ready()
        rc = fc_app.main(["config", "--target", f"127.0.0.1:{self.port}"])
        self.assertEqual(rc, 0)
        # Wert danach muss wieder 15 sein.
        link = fcio.Link(f"127.0.0.1:{self.port}")
        link.send(b"#")
        fc_app._read_until_quiet(link)
        link.send(b"get failsafe_delay\n")
        out = fc_app._read_until_quiet(link)
        link.send(b"exit noreboot\n")
        fc_app._read_until_quiet(link)
        _close_link(link)
        self.assertIn("failsafe_delay = 15", out.decode("utf-8", "replace"))


class ConfigMockTests(unittest.TestCase):
    def test_forgetting_mock_not_passed(self):
        factory = MockFactory(forget=True)
        data = fc_app.run_config(factory.connect)
        self.assertFalse(data["passed"])


class ClockTests(unittest.TestCase):
    def _run_with_rate(self, rate, fw_offset=0.0, seconds=60, runs=1):
        clock = FakeClock(rate=rate, fw_offset=fw_offset)

        class LiveFactory:
            @property
            def fw_now(self):
                return clock.fw_now

            def connect(self):
                return ClockLink(self)

        with mock.patch("time.monotonic", clock.monotonic), \
             mock.patch("time.sleep", clock.sleep):
            return fc_app.run_clock(LiveFactory().connect, seconds=seconds, runs=runs)

    def test_zero_percent(self):
        data = self._run_with_rate(1.0)
        self.assertTrue(data["passed"])
        self.assertAlmostEqual(data["mean"], 0.0, places=4)

    def test_plus_004_percent(self):
        data = self._run_with_rate(1.0004)
        self.assertTrue(data["passed"])

    def test_plus_006_percent(self):
        data = self._run_with_rate(1.0006)
        self.assertFalse(data["passed"])

    def test_minus_006_percent(self):
        data = self._run_with_rate(0.9994)
        self.assertFalse(data["passed"])

    def test_overflow(self):
        # Firmware-Uhr ueberquert 2**32 waehrend der Messung.
        data = self._run_with_rate(1.0, fw_offset=2 ** 32 - 1, seconds=60)
        self.assertTrue(data["passed"])


class RebootMockTests(unittest.TestCase):
    def test_one_failed_round(self):
        factory = MockFactory()
        state = {"first": False, "fail_remaining": 0}

        def connect():
            if not state["first"]:
                state["first"] = True
                state["fail_remaining"] = 105  # Wiederverbindung schlaegt fehl
                return MockLink(factory)
            if state["fail_remaining"] > 0:
                state["fail_remaining"] -= 1
                raise ConnectionError("mock: kommt nicht zurueck")
            return MockLink(factory)

        data = fc_app.run_reboot(connect, count=3)
        self.assertEqual(data["errors"], 1)


class BootloaderMockTests(unittest.TestCase):
    def _listing(self, layout):
        return (
            '[0483:df11] Found DFU device at path="usb0", '
            'alt=0, name="@Internal Flash /0x08000000/' + layout + '"\n'
        )

    def _run(self, listing_calls, layout, board="STM32F411"):
        calls = {"n": 0, "leave": []}
        clock = FakeClock()

        def listing_fn():
            calls["n"] += 1
            if calls["n"] <= listing_calls:
                return ""
            return self._listing(layout)

        def leave_fn(b):
            calls["leave"].append(b)
            return 0

        factory = MockFactory(board=board)
        with mock.patch("time.monotonic", clock.monotonic), \
             mock.patch("time.sleep", clock.sleep):
            return fc_app.run_bootloader(factory.connect, board, count=1,
                                        listing_fn=listing_fn, leave_fn=leave_fn), calls

    def test_four_seconds_pass(self):
        # Poll alle 0.2 s: nach 20 Polls (4 s) erscheint das Geraet.
        data, calls = self._run(20, "04*016Kg,01*064Kg,03*128Kg")
        self.assertTrue(data["passed"])
        self.assertEqual(calls["leave"], ["STM32F411"])

    def test_six_seconds_fail(self):
        data, calls = self._run(30, "04*016Kg,01*064Kg,03*128Kg")
        self.assertFalse(data["passed"])
        self.assertEqual(calls["leave"], ["STM32F411"])

    def test_foreign_device_exit_3(self):
        factory = MockFactory()
        leave_calls = []

        def leave_fn(b):
            leave_calls.append(b)
            return 0

        def listing_fn():
            # Fremdes Geraet (G431-Layout), nicht F411.
            return self._listing("04*016Kg,01*064Kg,02*128Kg")

        with self.assertRaises(fc_app.SetupDefect):
            fc_app.run_bootloader(factory.connect, "STM32F411", count=1,
                                 listing_fn=listing_fn, leave_fn=leave_fn)
        self.assertEqual(leave_calls, [])


if __name__ == "__main__":
    unittest.main()
