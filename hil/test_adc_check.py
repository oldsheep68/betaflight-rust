# SPDX-License-Identifier: GPL-3.0-or-later
"""Bewertung in adc_check.py ohne Hardware."""
import unittest

import adc_check

GOOD = dict(battery_raw=5, current_raw=3, rssi_raw=40, vref_mv=3298, overruns=0, core_c=41)


def failed(change=None, battery=0, lost=0):
    readings = [dict(GOOD), dict(GOOD, **(change or {}))]
    return [c["name"] for c in adc_check.judge(readings, battery, lost) if not c["ok"]]


class Judge(unittest.TestCase):
    def test_good(self):
        self.assertEqual(failed(), [])

    def test_each_fault(self):
        self.assertEqual(failed(dict(vref_mv=0)), ["Versorgung", "Versorgung ruhig"])
        self.assertEqual(failed(dict(vref_mv=3270)), ["Versorgung ruhig"])
        self.assertEqual(failed(dict(core_c=-12)), ["Chiptemperatur", "Temperatur ruhig"])
        self.assertEqual(failed(dict(core_c=55)), ["Temperatur ruhig"])
        self.assertEqual(failed(dict(rssi_raw=5000)), ["Rohwerte"])
        self.assertEqual(failed(dict(battery_raw=200)), ["Akkuspannung"])
        self.assertEqual(failed(dict(overruns=1)), ["Verpasste Werte"])
        self.assertEqual(failed(lost=1), ["Gyro verloren"])

    def test_battery(self):
        raw = round(16.0 * 4095 * 1000 / 11 / 3298)
        both = [dict(GOOD, battery_raw=raw)] * 2
        self.assertTrue(all(c["ok"] for c in adc_check.judge(both, 16.0, 0)))
        self.assertFalse(all(c["ok"] for c in adc_check.judge(both, 14.8, 0)))


if __name__ == "__main__":
    unittest.main()
