# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft flash_check.py ohne Hardware, mit einer nachgestellten Gegenstelle."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import flash_check
from test_baro_check import Board as BaroBoard


class Board(BaroBoard):
    started = 0

    def send(self, data):
        text = data.decode().strip()
        if text == "flash_test start":
            self.started = 1
            self.out += b"flash_test start\r\nstart = OK\r\n# "
        elif text == "flash_test":
            self.started += self.started > 0
            v = dict(state="DONE" if self.started > 3 else "RUNNING", jedec=0xEF4017, size_kib=8192, osd=27, pages=256,
                     errors=0, bus_errors=0, program_ms=300, erase_ms=150)
            v.update(self.f)
            self.out += ("flash_test\r\n" + "".join(f"{k} = {x}\r\n" for k, x in v.items()) + "# ").encode()
        else:
            super().send(data)


def failed(osd=True, limit=5, **faults):
    checks, _ = flash_check.measure(Board(**faults), 0xEF4017, 8192, osd, limit)
    return [c["name"] for c in checks if not c["ok"]]


class Test(unittest.TestCase):
    def test_all(self):
        self.assertEqual(failed(), [])
        self.assertEqual(failed(jedec=0), ["Kennung"])
        self.assertEqual(failed(size_kib=16384), ["Grösse"])
        self.assertEqual(failed(state="NOT_EMPTY"), ["Ablauf"])
        self.assertEqual(failed(state="RUNNING", limit=0.3), ["Ablauf"])
        self.assertEqual(failed(pages=255), ["Seiten"])
        self.assertEqual(failed(errors=1), ["Falsche Bytes"])
        self.assertEqual(failed(bus_errors=1), ["Busfehler"])
        self.assertEqual(failed(program_ms=0), ["Schreibzeit"])
        self.assertEqual(failed(erase_ms=0), ["Löschzeit"])
        checks, _ = flash_check.measure(Board(osd=0), 0xEF4017, 8192, True)
        self.assertEqual([c["name"] for c in checks if not c["ok"]], ["OSD (OSDM)"])
        self.assertEqual(failed(osd=False), [])


if __name__ == "__main__":
    unittest.main()
