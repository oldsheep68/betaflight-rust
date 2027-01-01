# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüfung von dshot_check.py mit künstlichen Aufnahmen, ohne Hardware."""

import random
import unittest
from collections import namedtuple

import dshot_check

Spec = namedtuple("Spec", ("start", "word", "nbits", "periods"), defaults=(16, None))

# Ruhe in Bitdauern vor dem ersten Paket, zwischen Paketen und am Fensterende
LEAD, GAP, TRAIL = 4, 4, 4

CHECKS = ("Bitdauer Mittel", "Bitdauer einzeln", "High-Anteil 0", "High-Anteil 1",
          "Prüfsumme", "Pakete je Fenster")


def make_word(value, telemetry, inverted):
    """16-Bit-Paket: 11 Bit Wert, 1 Bit Telemetrie, 4 Bit Prüfsumme über die oberen 12 Bit."""
    p = (value << 1) | int(telemetry)
    c = (p ^ (p >> 4) ^ (p >> 8)) & 0xF
    if inverted:
        c ^= 0xF
    return (p << 4) | c


class Gen:
    """Erzeugt künstliche Fenster: ein Byte je Abtastung, Bit n = Kanal n."""

    def __init__(self, rate_hz, protocol, high=(0.35, 0.70), inverted=False):
        self.bit = dshot_check.BIT_US[protocol] * rate_hz / 1e6
        self.bit_i = round(self.bit)
        self.high = high
        self.inverted = inverted
        self.idle = 1 if inverted else 0
        self.active = 1 - self.idle

    def word(self, value, telemetry=False):
        return make_word(value, telemetry, self.inverted)

    def channel(self, length, specs):
        """Pegelverlauf eines Kanals aus Paket-Beschreibungen."""
        lv = [self.idle] * length
        for spec in specs:
            pos = spec.start
            for k in range(spec.nbits):
                b = (spec.word >> (15 - k)) & 1
                a = round(self.high[b] * self.bit_i)
                p = spec.periods[k] if spec.periods else self.bit_i
                for i in range(pos, min(pos + a, length)):
                    lv[i] = self.active
                pos += p
        return lv

    def window(self, length, channels):
        """Pegelverläufe der Kanäle zu einem Fenster aus Bytes verbinden."""
        buf = bytearray(length)
        for ch, lv in enumerate(channels):
            for i, v in enumerate(lv):
                if v:
                    buf[i] |= 1 << ch
        return bytes(buf)


def geometry(gen, per_window=2, period=None, extra=0):
    """(Länge, Paket Anfänge in Abtastungen) für Standard-Fenster."""
    p = period or gen.bit_i
    starts = [(LEAD + f * (dshot_check.FRAME_BITS + GAP)) * p for f in range(per_window)]
    length = starts[-1] + dshot_check.FRAME_BITS * p + TRAIL * p + extra
    return length, starts


def capture(gen, windows=2, per_window=2, seed=1, period=None, extra=0, mutate=None):
    """Standard-Aufnahme mit zufälligen Werten; mutate(ch, w, f, spec) verändert je Paket."""
    rng = random.Random(seed)
    length, starts = geometry(gen, per_window, period, extra)
    bufs = []
    for w in range(windows):
        channels = []
        for ch in range(4):
            specs = []
            for f, s in enumerate(starts):
                spec = Spec(s, gen.word(rng.randrange(2048), bool(rng.randrange(2))),
                            dshot_check.FRAME_BITS,
                            [period] * dshot_check.FRAME_BITS if period else None)
                if mutate:
                    spec = mutate(ch, w, f, spec)
                if spec is not None:
                    specs.append(spec)
            channels.append(gen.channel(length, specs))
        bufs.append(gen.window(length, channels))
    return bufs


def failed(bufs, rate, protocol, **kw):
    """Namen der nicht bestandenen Prüfungen."""
    return {n for n, ok, _, _ in dshot_check.check(bufs, rate, protocol, **kw) if not ok}


class Good(unittest.TestCase):
    def test_protokolle_raten_richtung(self):
        seed = 0
        for protocol in (150, 300, 600):
            for rate in (12_000_000, 24_000_000):
                for inverted in (False, True):
                    seed += 1
                    with self.subTest(protocol=protocol, rate=rate, inverted=inverted):
                        gen = Gen(rate, protocol, inverted=inverted)
                        bufs = capture(gen, seed=seed)
                        self.assertEqual(failed(bufs, rate, protocol, inverted=inverted), set())

    def test_bitbang_pegel(self):
        rate, protocol = 12_000_000, 600
        gen = Gen(rate, protocol, high=(0.333, 0.667))
        bufs = capture(gen)
        self.assertEqual(failed(bufs, rate, protocol, high=(0.333, 0.667)), set())


class Errors(unittest.TestCase):
    def test_bitdauer_5_prozent_falsch(self):
        # 12 MHz / DShot600: 5 % sind 1 Abtastung, die Einzelfrist (2 % + 1) hält noch
        rate, protocol = 12_000_000, 600
        gen = Gen(rate, protocol)
        p = round(gen.bit_i * 1.05)
        bufs = capture(gen, period=p)
        self.assertEqual(failed(bufs, rate, protocol),
                         {f"M{m} Bitdauer Mittel" for m in range(1, 5)})

    def test_pruefsumme_falsch(self):
        rate, protocol = 24_000_000, 600
        gen = Gen(rate, protocol)

        def mut(ch, w, f, spec):
            return spec._replace(word=spec.word ^ 1) if (ch, w, f) == (1, 0, 0) else spec

        bufs = capture(gen, mutate=mut)
        self.assertEqual(failed(bufs, rate, protocol), {"M2 Prüfsumme"})

    def test_kanal_3_bits_spaeter(self):
        rate, protocol = 24_000_000, 600
        gen = Gen(rate, protocol)
        delay = 3 * gen.bit_i

        def mut(ch, w, f, spec):
            return spec._replace(start=spec.start + delay) if ch == 2 else spec

        bufs = capture(gen, extra=8 * gen.bit_i, mutate=mut)
        self.assertEqual(failed(bufs, rate, protocol), {"Gleichzeitig"})

    def test_kanal_stumm(self):
        rate, protocol = 24_000_000, 600
        gen = Gen(rate, protocol)

        def mut(ch, w, f, spec):
            return None if ch == 3 else spec

        bufs = capture(gen, mutate=mut)
        self.assertEqual(failed(bufs, rate, protocol),
                         {f"M4 {n}" for n in CHECKS} | {"Gleichzeitig"})

    def test_paket_am_rand_abgeschnitten(self):
        rate, protocol = 24_000_000, 600
        gen = Gen(rate, protocol)
        length, _ = geometry(gen)
        cut = length - 6 * gen.bit_i  # nur etwa 6 Bits passen ins Fenster

        def mut(ch, w, f, spec):
            if (ch, w) == (1, 1):
                return spec._replace(start=cut) if f == 0 else None
            return spec

        bufs = capture(gen, mutate=mut)
        self.assertEqual(failed(bufs, rate, protocol), {"M2 Pakete je Fenster"})
        # das abgeschnittene Paket wird gar nicht gelesen, stört also nichts
        self.assertEqual(dshot_check.frames(bufs[1], 1, rate, dshot_check.BIT_US[protocol]), [])

    def test_15_statt_16_bits(self):
        rate, protocol = 24_000_000, 600
        gen = Gen(rate, protocol)

        def mut(ch, w, f, spec):
            return spec._replace(nbits=15) if (ch, w, f) == (0, 0, 0) else spec

        bufs = capture(gen, mutate=mut)
        self.assertEqual(failed(bufs, rate, protocol), {"M1 Prüfsumme"})


class Frames(unittest.TestCase):
    rate, protocol = 12_000_000, 600

    def one_frame_buf(self, gen, word, start=100, nbits=16):
        b = gen.bit_i
        length = start + nbits * b + TRAIL * b
        idle = [gen.idle] * length
        ch = gen.channel(length, [Spec(start, word, nbits)])
        return gen.window(length, [ch, idle, idle, idle])

    def test_zeiten_und_inhalt(self):
        gen = Gen(self.rate, self.protocol)
        word = gen.word(0x123, True)
        buf = self.one_frame_buf(gen, word)
        fr = dshot_check.frames(buf, 0, self.rate, dshot_check.BIT_US[self.protocol])
        self.assertEqual(len(fr), 1)
        f = fr[0]
        self.assertEqual(f.start, 100)
        b = gen.bit_i
        expected = []
        for k in range(16):
            bit = (word >> (15 - k)) & 1
            a = round(gen.high[bit] * b)
            expected.append((a, b - a if k < 15 else 0))
        self.assertEqual(f.bits, expected)
        self.assertEqual((f.value, f.telemetry, f.ok), (0x123, True, True))

    def test_invertiert(self):
        gen = Gen(self.rate, self.protocol, inverted=True)
        buf = self.one_frame_buf(gen, gen.word(0x123, True))
        fr = dshot_check.frames(buf, 0, self.rate, dshot_check.BIT_US[self.protocol], inverted=True)
        self.assertEqual(len(fr), 1)
        self.assertEqual((fr[0].value, fr[0].telemetry, fr[0].ok), (0x123, True, True))
        # dieselbe Wellenform mit nicht invertierter Prüfsumme ist fehlerhaft
        buf2 = self.one_frame_buf(gen, make_word(0x123, True, False))
        fr2 = dshot_check.frames(buf2, 0, self.rate, dshot_check.BIT_US[self.protocol], inverted=True)
        self.assertEqual(len(fr2), 1)
        self.assertFalse(fr2[0].ok)

    def test_pruefsumme_bekannte_werte(self):
        self.assertEqual(make_word(0, False, False), 0x0000)
        self.assertEqual(make_word(1, False, False), 0x0022)
        self.assertEqual(make_word(2047, True, False), 0xFFFF)
        self.assertEqual(make_word(2047, True, True), 0xFFF0)

    def test_ruhe_grenze(self):
        gen = Gen(self.rate, self.protocol)
        b = gen.bit_i
        word = gen.word(7)
        start1 = LEAD * b
        # 3 Bitdauern Ruhe dazwischen: zwei Pakete
        start2 = start1 + 16 * b + 3 * b
        length = start2 + 16 * b + TRAIL * b
        idle = [gen.idle] * length
        buf = gen.window(length, [gen.channel(length, [Spec(start1, word), Spec(start2, word)]),
                                  idle, idle, idle])
        fr = dshot_check.frames(buf, 0, self.rate, dshot_check.BIT_US[self.protocol])
        self.assertEqual([f.start for f in fr], [start1, start2])
        # 2 Bitdauern Ruhe dazwischen: ein einziges Paket mit 32 Bits
        start2 = start1 + 16 * b + 2 * b
        length = start2 + 16 * b + TRAIL * b
        idle = [gen.idle] * length
        buf = gen.window(length, [gen.channel(length, [Spec(start1, word), Spec(start2, word)]),
                                  idle, idle, idle])
        fr = dshot_check.frames(buf, 0, self.rate, dshot_check.BIT_US[self.protocol])
        self.assertEqual(len(fr), 1)
        self.assertEqual(len(fr[0].bits), 32)
        self.assertFalse(fr[0].ok)

    def test_am_rand_abgeschnitten_zählt_nicht(self):
        gen = Gen(self.rate, self.protocol)
        b = gen.bit_i
        length = 44 * b
        start = length - 6 * b
        idle = [gen.idle] * length
        buf = gen.window(length, [gen.channel(length, [Spec(start, gen.word(7))]), idle, idle, idle])
        self.assertEqual(dshot_check.frames(buf, 0, self.rate, dshot_check.BIT_US[self.protocol]), [])

    def test_stummer_kanal_ist_keine_ausnahme(self):
        gen = Gen(self.rate, self.protocol)
        buf = gen.window(1000, [[gen.idle] * 1000] * 4)
        self.assertEqual(dshot_check.frames(buf, 2, self.rate, dshot_check.BIT_US[self.protocol]), [])
        # auch check() wirft keine Ausnahme und lässt alles scheitern
        self.assertEqual(len(failed([buf], self.rate, self.protocol)), 4 * len(CHECKS) + 1)


if __name__ == "__main__":
    unittest.main()
