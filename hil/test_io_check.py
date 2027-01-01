# SPDX-License-Identifier: GPL-3.0-or-later
"""Bewertung in io_check.py ohne Hardware."""
import unittest

import io_check

GOOD_BLOCK = """tx 8N1 good=32 bad=0 parity=0 stop=0 frame=1000
tx 8E1 good=32 bad=0 parity=0 stop=0 frame=1100
tx 8E2 good=32 bad=0 parity=0 stop=0 frame=1200
rx 8N1 half=1 good=32 bad=0 lost=0 level=0
rx 8E1 half=1 good=32 bad=0 lost=0 level=0
rx 8E2 half=1 good=32 bad=0 lost=0 level=0
rx 8N1 half=0 good=32 bad=0 lost=0 level=0
rx 8E2 half=0 good=32 bad=0 lost=0 level=0
adc ok a0=12 a1=15 ts=1742 vref=1487 vdda=3302 over=0
end
"""


def violations(text):
    return io_check.check(text)


class Good(unittest.TestCase):
    def test_good_block(self):
        self.assertEqual(violations(GOOD_BLOCK), [])

    def test_two_blocks_takes_last(self):
        bad = GOOD_BLOCK.replace("good=32", "good=10", 1)
        text = bad + GOOD_BLOCK
        self.assertEqual(violations(text), [])

    def test_partial_trailing_block_ignored(self):
        text = GOOD_BLOCK + "tx 8N1 good=3"
        self.assertEqual(violations(text), [])


class UartFaults(unittest.TestCase):
    def test_every_counter_in_every_line(self):
        lines = GOOD_BLOCK.strip().split("\n")
        checked = 0
        for i, line in enumerate(lines[:8]):
            for field in line.split()[2:]:
                key, value = field.split("=")
                if key == "half":
                    continue
                wrong = line.replace(field, f"{key}={int(value) - 6 if key in ('good', 'frame') else 1}")
                v = violations("\n".join(lines[:i] + [wrong] + lines[i + 1:]) + "\n")
                self.assertEqual(len(v), 1, f"{wrong}: {v}")
                self.assertIn(f"{key}=", v[0])
                checked += 1
        self.assertEqual(checked, 3 * 5 + 5 * 4)

    def test_frame_without_parity_bit(self):
        v = violations(GOOD_BLOCK.replace("frame=1100", "frame=1000"))
        self.assertEqual(v, ["tx 8E1: frame=1000, erwartet 1100"])

    def test_missing_line(self):
        lines = GOOD_BLOCK.strip().split("\n")
        for i in range(8):
            v = violations("\n".join(lines[:i] + lines[i + 1:]) + "\n")
            self.assertEqual(len(v), 1, v)
            self.assertIn(f"{lines[i][:2]}-Zeilen", v[0])

    def test_start_and_unreadable(self):
        for text in ("tx 8N1 start=fehler", "tx 8N1 startbit=fehlt", "tx kaputt"):
            v = violations(GOOD_BLOCK.replace("tx 8N1 good=32 bad=0 parity=0 stop=0 frame=1000", text))
            self.assertIn(f"Zeile mit Fehler: {text}", v)


class AdcFaults(unittest.TestCase):
    def _fail(self, old, new):
        text = GOOD_BLOCK.replace(old, new)
        v = violations(text)
        self.assertTrue(v, f"keine Verstösse für {new}")
        return v

    def test_adc_fehler(self):
        text = GOOD_BLOCK.replace(
            "adc ok a0=12 a1=15 ts=1742 vref=1487 vdda=3302 over=0",
            "adc fehler",
        )
        v = violations(text)
        self.assertIn("adc fehler", v)

    def test_a0_out_of_range(self):
        v = self._fail("a0=12", "a0=5000")
        self.assertTrue(any("a0=5000" in x for x in v))

    def test_a1_out_of_range(self):
        v = self._fail("a1=15", "a1=4096")
        self.assertTrue(any("a1=4096" in x for x in v))

    def test_ts_too_low(self):
        v = self._fail("ts=1742", "ts=1000")
        self.assertTrue(any("ts=1000" in x for x in v))

    def test_ts_too_high(self):
        v = self._fail("ts=1742", "ts=1950")
        self.assertTrue(any("ts=1950" in x for x in v))

    def test_vref_too_low(self):
        v = self._fail("vref=1487", "vref=1300")
        self.assertTrue(any("vref=1300" in x for x in v))

    def test_vref_too_high(self):
        v = self._fail("vref=1487", "vref=1700")
        self.assertTrue(any("vref=1700" in x for x in v))

    def test_vdda_too_low(self):
        v = self._fail("vdda=3302", "vdda=3100")
        self.assertTrue(any("vdda=3100" in x for x in v))

    def test_vdda_too_high(self):
        v = self._fail("vdda=3302", "vdda=3500")
        self.assertTrue(any("vdda=3500" in x for x in v))

    def test_over_nonzero(self):
        v = self._fail("over=0", "over=2")
        self.assertTrue(any("over=2" in x for x in v))

    def test_missing_adc_line(self):
        lines = GOOD_BLOCK.strip().split("\n")
        text = "\n".join(lines[:8] + ["end"]) + "\n"
        v = violations(text)
        self.assertTrue(any("1 adc-Zeile" in x for x in v))

    def test_unparseable_adc_line(self):
        text = GOOD_BLOCK.replace(
            "adc ok a0=12 a1=15 ts=1742 vref=1487 vdda=3302 over=0",
            "adc kaputt",
        )
        v = violations(text)
        self.assertTrue(any("unlesbare adc-Zeile" in x for x in v))


class NoBlock(unittest.TestCase):
    def test_empty(self):
        self.assertEqual(violations(""), ["kein vollständiger Block gefunden"])

    def test_no_end(self):
        text = "tx 8N1 good=32 bad=0 parity=0 stop=0 frame=1000\n"
        self.assertEqual(violations(text), ["kein vollständiger Block gefunden"])

    def test_only_end(self):
        self.assertEqual(violations("end\n"), ["kein vollständiger Block gefunden"])


if __name__ == "__main__":
    unittest.main()
