#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests fuer gyro_rate.py mit nachgebildeter Verbindung, ohne
serielle Schnittstelle."""

import io
import json
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

import fcport
import gyro_rate


def make_stats(mode="INT_DMA", exti=1000, done=999, aborted=0,
               frames=None, max_us=100, min_us=90, dma_us=5,
               sensor="ICM42688P", temp=25):
    if frames is None:
        frames = done
    lines = [
        f"sensor = {sensor}",
        f"mode = {mode}",
        f"exti = {exti}",
        f"done = {done}",
        f"aborted = {aborted}",
        f"frames = {frames}",
        f"min_us = {min_us}",
        f"max_us = {max_us}",
        f"dma_us = {dma_us}",
        "gyro = 1,2,3",
        "acc = 2048,0,0",
        f"temp = {temp}",
    ]
    return ("\r\n".join(lines) + "\r\n").encode("utf-8")


def q(mode="INT_DMA", exti=1000, done=999, aborted=0, frames=None,
       max_us=100):
    if frames is None:
        frames = done
    return {"mode": mode, "exti": exti, "done": done,
            "aborted": aborted, "frames": frames, "max_us": max_us}


def first_good():
    return [q() for _ in range(5)]


def second_good():
    return [q(exti=9000, done=8999, frames=8999) for _ in range(5)]


class FakeLink:
    """Nachgebildete CLI-Verbindung; Antworten kommen in Stuecken."""

    def __init__(self, responses, chunk_size=None, unknown=False):
        self.responses = list(responses)
        self.chunk_size = chunk_size
        self.unknown = unknown
        self.sent = []
        self._chunks = []
        self._last = None

    def _enqueue(self, data):
        if self.chunk_size is None:
            self._chunks.append(data)
        else:
            for i in range(0, len(data), self.chunk_size):
                self._chunks.append(data[i:i + self.chunk_size])

    def send(self, data):
        self.sent.append(data)
        stripped = data.strip().decode("utf-8", "replace")
        if stripped == "#":
            self._enqueue(b"#>\r\n")
        elif stripped == "gyro_stats reset":
            if self.unknown:
                self._enqueue(b"gyro_stats reset\r\n"
                              b"UNKNOWN COMMAND, TRY 'HELP'\r\n")
            else:
                self._enqueue(b"gyro_stats reset\r\nreset = OK\r\n")
        elif stripped == "gyro_stats":
            if self.unknown:
                self._enqueue(b"gyro_stats\r\n"
                              b"UNKNOWN COMMAND, TRY 'HELP'\r\n")
            else:
                if self.responses:
                    response = self.responses.pop(0)
                    self._last = response
                elif self._last is not None:
                    response = self._last
                else:
                    response = make_stats()
                self._enqueue(b"gyro_stats\r\n" + response)
        elif stripped == "exit noreboot":
            self._enqueue(b"exit noreboot\r\n")
        else:
            self._enqueue(b"UNKNOWN COMMAND, TRY 'HELP'\r\n")
        return len(data)

    def recv(self):
        if self._chunks:
            return self._chunks.pop(0)
        return b""

    def close(self):
        pass


def good_responses():
    """INIT, dann INT_DMA, erster und zweiter Stand."""
    return [
        make_stats(mode="INIT", exti=500, done=499, frames=499),
        make_stats(mode="INT_DMA", exti=600, done=599, frames=599),
    ] + [make_stats(exti=1000, done=999, frames=999)
         for _ in range(5)] + [
        make_stats(exti=5080, done=5079, frames=5079)
        for _ in range(5)
    ]


class JudgeTestCase(unittest.TestCase):
    def test_all_good(self):
        result = gyro_rate.judge(first_good(), second_good(), 1.0, 8000)
        self.assertTrue(result["passed"])
        self.assertEqual([c["ok"] for c in result["checks"]],
                         [True] * 6)
        self.assertEqual(result["rate"], 8000.0)
        self.assertEqual(result["verloren"], 0)

    def test_mode_not_int_dma(self):
        second = second_good()
        second[0]["mode"] = "DMA"
        result = gyro_rate.judge(first_good(), second, 1.0, 8000)
        self.assertFalse(result["passed"])
        self.assertFalse(result["checks"][0]["ok"])
        self.assertTrue(all(c["ok"] for c in result["checks"][1:]))

    def test_rate_just_over_and_just_within(self):
        over = [q(exti=9161, done=9160, frames=9160) for _ in range(5)]
        result = gyro_rate.judge(first_good(), over, 1.0, 8000)
        self.assertFalse(result["passed"])
        self.assertFalse(result["checks"][1]["ok"])
        within = [q(exti=9160, done=9159, frames=9159)
                  for _ in range(5)]
        result = gyro_rate.judge(first_good(), within, 1.0, 8000)
        self.assertTrue(result["passed"])
        self.assertTrue(result["checks"][1]["ok"])

    def test_verloren_uses_minimum(self):
        # Eine Abfrage mitten im Lesevorgang: exti-done = 2, Minimum 1.
        second = [
            q(exti=9000, done=8999),
            q(exti=9002, done=9000),
            q(exti=9004, done=9002),
            q(exti=9006, done=9005),
            q(exti=9008, done=9007),
        ]
        result = gyro_rate.judge(first_good(), second, 1.0, 8000)
        self.assertTrue(result["passed"])
        self.assertEqual(result["verloren"], 0)
        lost = [q(exti=9000, done=8998, frames=8998) for _ in range(5)]
        result = gyro_rate.judge(first_good(), lost, 1.0, 8000)
        self.assertFalse(result["passed"])
        self.assertFalse(result["checks"][2]["ok"])
        self.assertEqual(result["verloren"], 1)

    def test_aborted_changed(self):
        second = [q(exti=9000, done=8999, frames=8999, aborted=1)
                  for _ in range(5)]
        result = gyro_rate.judge(first_good(), second, 1.0, 8000)
        self.assertFalse(result["passed"])
        self.assertFalse(result["checks"][3]["ok"])
        self.assertTrue(all(c["ok"] for c in result["checks"][:3]
                            + result["checks"][4:]))

    def test_max_us_just_within_and_just_over(self):
        within = [q(exti=9000, done=8999, frames=8999, max_us=187)
                  for _ in range(5)]
        self.assertTrue(gyro_rate.judge(
            first_good(), within, 1.0, 8000)["passed"])
        over = [q(exti=9000, done=8999, frames=8999, max_us=188)
                for _ in range(5)]
        result = gyro_rate.judge(first_good(), over, 1.0, 8000)
        self.assertFalse(result["passed"])
        self.assertFalse(result["checks"][4]["ok"])
        # Groesster Wert des zweiten Standes zaehlt.
        late = [q(exti=9000, done=8999, frames=8999, max_us=100)
                for _ in range(4)] + [
            q(exti=9000, done=8999, frames=8999, max_us=188)]
        self.assertFalse(gyro_rate.judge(
            first_good(), late, 1.0, 8000)["checks"][4]["ok"])

    def test_frames_just_within_and_just_under(self):
        within = [q(exti=9000, done=8999, frames=8919)
                  for _ in range(5)]
        self.assertTrue(gyro_rate.judge(
            first_good(), within, 1.0, 8000)["passed"])
        under = [q(exti=9000, done=8999, frames=8918)
                 for _ in range(5)]
        result = gyro_rate.judge(first_good(), under, 1.0, 8000)
        self.assertFalse(result["passed"])
        self.assertFalse(result["checks"][5]["ok"])

    def test_wraparound(self):
        base = 2 ** 32 - 100
        first = [q(exti=base, done=base - 1, frames=base - 1)
                 for _ in range(5)]
        second = [q(exti=7900, done=7899, frames=7899)
                  for _ in range(5)]
        result = gyro_rate.judge(first, second, 1.0, 8000)
        self.assertTrue(result["passed"], result)
        self.assertEqual(result["delta_exti"], 8000)
        self.assertEqual(result["delta_done"], 8000)
        self.assertEqual(result["verloren"], 0)

    def test_first_query_counts_for_rate(self):
        second = [q(exti=9000, done=8999, frames=8999)]
        second += [q(exti=9100, done=9099, frames=9099)
                   for _ in range(4)]
        result = gyro_rate.judge(first_good(), second, 1.0, 8000)
        self.assertTrue(result["passed"], result)


class RunTestCase(unittest.TestCase):
    def test_run_good_split_answer(self):
        link = FakeLink(good_responses(), chunk_size=7)
        result = gyro_rate.run_measurement(link, 0.5, 8000)
        self.assertTrue(result["passed"], result)
        self.assertEqual(len(result["first"]), 5)
        self.assertEqual(len(result["second"]), 5)
        self.assertIn(b"#", link.sent)
        self.assertIn(b"gyro_stats reset\n", link.sent)
        self.assertIn(b"exit noreboot\n", link.sent)

    def test_unknown_command_is_setup_defect(self):
        link = FakeLink([], unknown=True)
        with self.assertRaises(gyro_rate.SetupDefect):
            gyro_rate.run_measurement(link, 0.1, 8000)

    def test_stays_init(self):
        link = FakeLink([make_stats(mode="INIT")])
        session = gyro_rate.Session(link)
        with self.assertRaises(gyro_rate.SetupDefect):
            gyro_rate._wait_until_not_init(session, timeout=0.3)


class MainTestCase(unittest.TestCase):
    def run_main(self, argv, link=None, find_side_effect=None):
        out = io.StringIO()
        if link is None:
            link = FakeLink(good_responses())
        find_mock = mock.patch.object(
            fcport, "find",
            return_value="/dev/ttyACM0" if find_side_effect is None else None,
            side_effect=find_side_effect)
        open_mock = mock.patch.object(gyro_rate, "open_link",
                                     return_value=link)
        with find_mock, open_mock, redirect_stdout(out):
            return gyro_rate.main(argv), out.getvalue()

    def test_main_good_exit_0(self):
        rc, out = self.run_main(["--seconds", "0.5", "--rate", "8000"])
        self.assertEqual(rc, 0, out)
        lines = out.strip().splitlines()
        self.assertEqual(len(lines), 7, out)
        self.assertEqual(lines[-1], "BESTANDEN")
        self.assertTrue(all("Soll=" in line and "Ist=" in line
                            for line in lines[:-1]))

    def test_main_bad_rate_exit_1(self):
        responses = good_responses()
        # Zweiter Stand: delta_exti nur 1000 statt 8000.
        responses[-5:] = [make_stats(exti=2000, done=1999, frames=1999)
                          for _ in range(5)]
        rc, out = self.run_main(
            ["--seconds", "0.5", "--rate", "8000"],
            link=FakeLink(responses))
        self.assertEqual(rc, 1, out)
        self.assertEqual(out.strip().splitlines()[-1], "NICHT BESTANDEN")

    def test_main_no_port_exit_3(self):
        rc, out = self.run_main(
            ["--seconds", "0.5", "--rate", "8000"],
            find_side_effect=fcport.NoPort("kein Gerät"))
        self.assertEqual(rc, 3)

    def test_main_unknown_command_exit_3(self):
        rc, out = self.run_main(
            ["--seconds", "0.5", "--rate", "8000"],
            link=FakeLink([], unknown=True))
        self.assertEqual(rc, 3)

    def test_main_evidence_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            evidence = Path(tmp) / "gyro.json"
            with mock.patch.object(gyro_rate, "evidence_path",
                                   return_value=evidence):
                rc, out = self.run_main(
                    ["--seconds", "0.5", "--rate", "8000",
                     "--evidence", "T-645-T1"])
            self.assertEqual(rc, 0, out)
            payload = json.loads(evidence.read_text(encoding="utf-8"))
            self.assertEqual(payload["device"], "/dev/ttyACM0")
            self.assertTrue(payload["passed"])
            self.assertEqual(len(payload["first"]), 5)
            self.assertEqual(len(payload["second"]), 5)
            self.assertEqual(payload["second"][0]["exti"], 5080)


class OpenRetryTest(unittest.TestCase):
    def test_missing_rights_are_retried_other_errors_not(self):
        calls = []

        def opener(port):
            calls.append(port)
            if len(calls) < 3:
                raise PermissionError(13, "Permission denied")
            return "link"

        self.assertEqual(gyro_rate.open_with_retry("p", opener), "link")
        self.assertEqual(len(calls), 3)

        def missing(port):
            calls.append(port)
            raise FileNotFoundError(2, "fehlt")

        with self.assertRaises(FileNotFoundError):
            gyro_rate.open_with_retry("p", missing)
        self.assertEqual(len(calls), 4)

        def denied(port):
            raise PermissionError(13, "Permission denied")

        with self.assertRaises(PermissionError):
            gyro_rate.open_with_retry("p", denied, limit=0.2)


if __name__ == "__main__":
    unittest.main()
