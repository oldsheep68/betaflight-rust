# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft baro_check.py ohne Hardware, mit einer nachgestellten Gegenstelle."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import baro_check


class Board:
    def __init__(self, **faults):
        self.out, self.n, self.f = b"", 0, faults

    def send(self, data):
        text = data.decode().strip()
        self.n += 1
        if text == "baro_stats":
            p = self.f.get("pressure", 96000) + self.n % 3
            self.out += (f"baro_stats\r\nsensor = {self.f.get('sensor', 'DPS310')}\r\npressure_pa = {p}\r\n"
                         f"temp_centi = 2512\r\nsamples = {self.n * self.f.get('step', 10)}\r\n"
                         f"bus_errors = {self.f.get('errors', 0)}\r\n# ").encode()
        elif text == "gyro_stats":
            done = self.n * 1000 - (self.f.get("lost", 0) if self.n > 9 else 0)
            v = dict(sensor="ICM42688P", mode="INT_DMA", exti=self.n * 1000, done=done, aborted=0, frames=done,
                     min_us=120, max_us=130, dma_us=10, gyro="0,0,0", acc="0,0,2048", temp=25)
            self.out += ("gyro_stats\r\n" + "".join(f"{k} = {x}\r\n" for k, x in v.items()) + "# ").encode()

    def recv(self):
        out, self.out = self.out, b""
        return out


def failed(**faults):
    checks, _, _ = baro_check.measure(Board(**faults), 0.5, "DPS310")
    return [c["name"] for c in checks if not c["ok"]]


class Test(unittest.TestCase):
    def test_all(self):
        self.assertEqual(failed(), [])
        self.assertEqual(failed(sensor="BMP280"), ["Baustein"])
        self.assertEqual(failed(errors=1), ["Busfehler"])
        self.assertEqual(failed(pressure=50000), ["Druck"])
        self.assertEqual(failed(step=0), ["Messwerte je s"])
        self.assertEqual(failed(lost=1), ["Gyro verloren"])


if __name__ == "__main__":
    unittest.main()
