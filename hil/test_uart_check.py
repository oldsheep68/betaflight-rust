# SPDX-License-Identifier: GPL-3.0-or-later
"""Bewertung und Abfrage in uart_check.py ohne Hardware."""
import unittest

import uart_check

GOOD = dict(bytes=uart_check.BYTES, missing=0, wrong=0, lost=0, off_permille=2)


def failed(change=None, lost=0, expected=(1, 2)):
    good = {i: dict(GOOD) if i <= 2 else None for i in range(1, 7)}
    bad = {**good, 2: change if change is None else dict(GOOD, **change)}
    return [c["name"] for c in uart_check.judge([good, bad, good], set(expected), lost) if not c["ok"]]


class Judge(unittest.TestCase):
    def test_good(self):
        self.assertEqual(failed({}), [])

    def test_each_fault(self):
        for change in (None, dict(bytes=GOOD["bytes"] - 1), dict(missing=1), dict(wrong=1), dict(lost=1),
                       dict(off_permille=6)):
            self.assertEqual(failed(change), ["UART2"], change)
        self.assertEqual(failed({}, lost=3), ["Gyro verloren"])
        self.assertEqual(failed({}, expected=(1,)), ["UART2"])
        self.assertEqual(failed({}, expected=(1, 2, 5)), ["UART5"])


class Query(unittest.TestCase):
    def test_parse(self):
        lines = ["uart_test", "runs = 3", "uart1 = 4688,1,2,3,4"] + [f"uart{i} = NONE" for i in range(2, 7)]

        class Session:
            class link:
                send = staticmethod(lambda data: None)

            _read_line = staticmethod(lambda: lines.pop(0) if lines else None)

        runs, ports = uart_check.query(Session)
        self.assertEqual((runs, ports[2]), (3, None))
        self.assertEqual(ports[1], dict(bytes=4688, missing=1, wrong=2, lost=3, off_permille=4))


if __name__ == "__main__":
    unittest.main()
