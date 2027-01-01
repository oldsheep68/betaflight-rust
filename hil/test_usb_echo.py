#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests für fcport.py und usb_echo.py ohne echte Schnittstelle."""

import io
import json
import sys
import threading
import time
import types
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

import fcport
import usb_echo


class FakePort:
    def __init__(self, device, vid=0x0483, pid=0x5740,
                 manufacturer="Betaflight", product=None):
        self.device = device
        self.vid = vid
        self.pid = pid
        self.manufacturer = manufacturer
        self.product = product


def betaflight(device="/dev/ttyACM0", product="Betaflight (BLACKPILLF411)"):
    return FakePort(device, product=product)


def st_link(device="/dev/ttyACM1"):
    return FakePort(device, pid=0x374b, manufacturer="ST",
                    product="ST-LINK")


class EchoLink:
    """Echo-Attrappe; Senden und Lesen sind thread-sicher."""

    def __init__(self, swallow_at=None, flip_at=None, append_extra=False,
                 limit_per_write=None, silent_after=None, total=None):
        self._lock = threading.Lock()
        self._buffer = bytearray()
        self._ingested = 0
        self._echoed = 0
        self._written = 0
        self._extra_pending = False
        self._extra_sent = False
        self.swallow_at = swallow_at
        self.flip_at = flip_at
        self.append_extra = append_extra
        self.limit_per_write = limit_per_write
        self.silent_after = silent_after
        self.total = total
        self.write_sizes = []

    def write(self, data):
        if self.limit_per_write is not None:
            data = data[:self.limit_per_write]
        self.write_sizes.append(len(data))
        with self._lock:
            for byte in data:
                if self.swallow_at is not None and self._ingested == self.swallow_at:
                    pass
                else:
                    if self.flip_at is not None and self._ingested == self.flip_at:
                        byte ^= 0x01
                    self._buffer.append(byte)
                self._ingested += 1
            self._written += len(data)
            if (self.append_extra and self.total is not None
                    and self._written >= self.total):
                self._extra_pending = True
        return len(data)

    def read(self, n):
        with self._lock:
            if self.silent_after is not None:
                remaining = self.silent_after - self._echoed
                if remaining <= 0:
                    return b""
                n = min(n, remaining)
            chunk = bytes(self._buffer[:n])
            del self._buffer[:n]
            self._echoed += len(chunk)
            if chunk:
                return chunk
            if self.append_extra and self._extra_pending and not self._extra_sent:
                self._extra_sent = True
                return b"\xff"
            return b""


def fake_serial_module(link):
    module = types.ModuleType("serial")

    class FakeSerial:
        def __init__(self, *args, **kwargs):
            self.args = args
            self.kwargs = kwargs
            self.link = link

        def write(self, data):
            return self.link.write(data)

        def read(self, n):
            return self.link.read(n)

        def close(self):
            pass

    module.Serial = FakeSerial
    return module


class ChooseTestCase(unittest.TestCase):
    def test_betaflight_next_to_st_link_both_orders(self):
        for ports in ([betaflight(), st_link()], [st_link(), betaflight()]):
            self.assertEqual(fcport.choose(ports), "/dev/ttyACM0")

    def test_at32_vid_accepted_only_for_betaflight(self):
        port = FakePort("/dev/ttyACM3", vid=0x2E3C)
        self.assertEqual(fcport.choose([port, st_link()]), "/dev/ttyACM3")
        with self.assertRaises(fcport.NoPort):
            fcport.choose([FakePort("/dev/ttyACM3", vid=0x2E3C,
                                    manufacturer="Artery")])

    def test_only_st_link_and_empty_list(self):
        with self.assertRaises(fcport.NoPort) as ctx:
            fcport.choose([st_link()])
        self.assertIn("0483:374b", str(ctx.exception))
        with self.assertRaises(fcport.NoPort):
            fcport.choose([])

    def test_wrong_manufacturer_or_none(self):
        ports = [
            FakePort("/dev/ttyACM0", manufacturer="Other"),
            FakePort("/dev/ttyACM1", manufacturer=None),
        ]
        for port in ports:
            with self.assertRaises(fcport.NoPort):
                fcport.choose([port])
        with self.assertRaises(fcport.NoPort) as ctx:
            fcport.choose(ports)
        self.assertIn("0483:5740", str(ctx.exception))

    def test_two_betaflight_and_product_unique(self):
        first = betaflight("/dev/ttyACM0", "Betaflight (BLACKPILLF411)")
        second = betaflight("/dev/ttyACM1", "Betaflight (STM32F405)")
        with self.assertRaises(fcport.NoPort):
            fcport.choose([first, second])
        self.assertEqual(
            fcport.choose([first, second], product="BLACKPILLF411"),
            "/dev/ttyACM0",
        )
        self.assertEqual(
            fcport.choose([first, second], product="STM32F405"),
            "/dev/ttyACM1",
        )
        # product=None am Gerät passt nicht zu einem Produkt-Filter.
        with self.assertRaises(fcport.NoPort):
            fcport.choose([betaflight("/dev/ttyACM0", None)],
                          product="BLACKPILLF411")

    def test_none_vid_pid(self):
        with self.assertRaises(fcport.NoPort):
            fcport.choose([FakePort("/dev/ttyACM0", vid=None, pid=None)])


class FindTestCase(unittest.TestCase):
    def test_multiple_immediately_noport(self):
        with mock.patch.object(fcport.list_ports, "comports",
                               return_value=[betaflight("/dev/ttyACM0"),
                                             betaflight("/dev/ttyACM1")]) as m:
            with self.assertRaises(fcport.NoPort):
                fcport.find()
            self.assertEqual(m.call_count, 1)

    def test_waits_until_device_appears(self):
        with mock.patch.object(
            fcport.list_ports, "comports",
            side_effect=[[], [], [betaflight()]]) as m:
            self.assertEqual(fcport.find(wait=5.0), "/dev/ttyACM0")
            self.assertEqual(m.call_count, 3)

    def test_no_device_within_wait(self):
        start = time.monotonic()
        with mock.patch.object(fcport.list_ports, "comports",
                               return_value=[]) as m:
            with self.assertRaises(fcport.NoPort):
                fcport.find(wait=0.35)
        self.assertGreaterEqual(time.monotonic() - start, 0.3)
        self.assertGreaterEqual(m.call_count, 2)


class RunEchoTestCase(unittest.TestCase):
    def test_clean_200000(self):
        link = EchoLink()
        result = usb_echo.run_echo(link, 200_000, seed=42)
        self.assertEqual(result["sent"], 200_000)
        self.assertEqual(result["received"], 200_000)
        self.assertEqual(result["errors"], 0)
        self.assertTrue(all(1 <= size <= 512 for size in link.write_sizes))
        self.assertEqual(sum(link.write_sizes), 200_000)

    def test_swallowed_byte_1000(self):
        link = EchoLink(swallow_at=1000)
        result = usb_echo.run_echo(link, 20_000, seed=7)
        self.assertEqual(result["received"], 19_999)
        self.assertGreaterEqual(result["errors"], 1)

    def test_flipped_bit(self):
        link = EchoLink(flip_at=0)
        result = usb_echo.run_echo(link, 10_000, seed=7)
        self.assertEqual(result["errors"], 1)

    def test_appended_byte(self):
        link = EchoLink(append_extra=True, total=10_000)
        result = usb_echo.run_echo(link, 10_000, seed=7)
        self.assertEqual(result["received"], 10_001)
        self.assertEqual(result["errors"], 1)

    def test_silent_after_5000(self):
        link = EchoLink(silent_after=5000)
        start = time.monotonic()
        result = usb_echo.run_echo(link, 20_000, seed=7, stall=0.3)
        self.assertLessEqual(time.monotonic() - start, 3.0)
        self.assertEqual(result["received"], 5000)
        self.assertEqual(result["errors"], 20_000 - 5000)

    def test_partial_write_10_per_call(self):
        link = EchoLink(limit_per_write=10)
        result = usb_echo.run_echo(link, 20_000, seed=7)
        self.assertEqual(result["sent"], 20_000)
        self.assertEqual(result["received"], 20_000)
        self.assertEqual(result["errors"], 0)


class MainTestCase(unittest.TestCase):
    def run_main(self, argv, link=None, ports=None, find_side_effect=None):
        out = io.StringIO()
        if link is not None:
            fake = fake_serial_module(link)
        else:
            fake = fake_serial_module(EchoLink())
        find_value = "/dev/ttyACM0"
        find_mock = mock.patch.object(
            fcport, "find",
            return_value=find_value if find_side_effect is None else None,
            side_effect=find_side_effect)
        ports_mock = None
        if ports is not None:
            ports_mock = mock.patch.object(
                fcport.list_ports, "comports", return_value=ports)
        with find_mock, mock.patch.dict(sys.modules, {"serial": fake}):
            if ports_mock is not None:
                with ports_mock:
                    with redirect_stdout(out):
                        return usb_echo.main(argv), out.getvalue()
            with redirect_stdout(out):
                return usb_echo.main(argv), out.getvalue()

    def test_main_clean_exit_0(self):
        rc, out = self.run_main(["--bytes", "1000"])
        self.assertEqual(rc, 0, out)
        self.assertEqual(len(out.strip().splitlines()), 1)

    def test_main_echo_error_exit_1(self):
        rc, out = self.run_main(["--bytes", "1000"],
                                link=EchoLink(flip_at=0))
        self.assertEqual(rc, 1, out)

    def test_main_no_port_exit_3(self):
        rc, out = self.run_main(["--bytes", "1000"],
                                find_side_effect=fcport.NoPort("kein Gerät"))
        self.assertEqual(rc, 3, out)

    def test_main_evidence_json(self):
        evidence = Path(self._tmp.name) / "echo.json"
        with mock.patch.object(usb_echo, "evidence_path",
                               return_value=evidence):
            rc, out = self.run_main(
                ["--bytes", "1000", "--evidence", "T-425-T1"],
                ports=[betaflight()])
        self.assertEqual(rc, 0, out)
        payload = json.loads(evidence.read_text(encoding="utf-8"))
        self.assertIn("date", payload)
        self.assertEqual(payload["device"], "/dev/ttyACM0")
        self.assertEqual(payload["vid"], 0x0483)
        self.assertEqual(payload["pid"], 0x5740)
        self.assertEqual(payload["manufacturer"], "Betaflight")
        self.assertEqual(payload["product"], "Betaflight (BLACKPILLF411)")
        self.assertEqual(payload["sent"], 1000)
        self.assertEqual(payload["received"], 1000)
        self.assertEqual(payload["errors"], 0)

    def setUp(self):
        import tempfile
        self._tmp = tempfile.TemporaryDirectory()

    def tearDown(self):
        self._tmp.cleanup()


if __name__ == "__main__":
    unittest.main()
