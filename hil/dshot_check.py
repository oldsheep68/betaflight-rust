#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Liest DShot-Pakete aus Aufnahmen des FX2-Logic-Analyzers und prüft sie.

Kanäle D0 bis D3 sind Motor 1 bis 4. Geprüft werden je Kanal die Bitdauer
(im Mittel und einzeln), der Anteil des aktiven Pegels für 0- und 1-Bits,
die Prüfsummen und mindestens ein Paket je Fenster; dazu, ob die Paket anfänge
aller vier Kanäle höchstens eine Bitdauer auseinander liegen. Pakete, die am
Rand eines Fensters abgeschnitten sind, zählen nicht; ein Paket beginnt nach
mindestens 3 Bitdauern Ruhe.

Aufruf: python3 hil/dshot_check.py --protocol 600 [--inverted] [--high 0.35,0.70]
        [--windows 4] [--rate 24000000] [--evidence <Test-ID>]
Exitcode 0: bestanden, 1: nicht bestanden, 3: Aufbau defekt (BenchError).
"""

import argparse
import json
import sys
from collections import namedtuple
from itertools import groupby
from pathlib import Path

# Bitdauer in µs je Protokoll (DShot150/300/600)
BIT_US = {150: 6.667, 300: 3.333, 600: 1.667}
# Kanäle des Logic Analyzers: D0..D3 = Motor 1..4
CHANNELS = 4
# Bits je Paket: 11 Wert, 1 Telemetrie, 4 Prüfsumme
FRAME_BITS = 16
# Ruhe vor und nach einem Paket in Bitdauern
IDLE_BITS = 3

Frame = namedtuple("Frame", ("start", "bits", "value", "telemetry", "ok"))


class BenchError(RuntimeError):
    """Fehler am Messaufbau, nicht am Prüfling."""


_TABLES = [bytes((b >> ch) & 1 for b in range(256)) for ch in range(8)]


def _levels(buf, channel):
    """Pegel des Kanals je Abtastung (0 oder 1)."""
    if not 0 <= channel < len(_TABLES):
        raise ValueError(f"Kanal {channel} ausserhalb 0..{len(_TABLES) - 1}")
    return buf.translate(_TABLES[channel])


def _runs(levels):
    """Pegelabschnitte als Liste (pegel, start, länge)."""
    out, pos = [], 0
    for level, group in groupby(levels):
        n = len(list(group))
        out.append((level, pos, n))
        pos += n
    return out


def _transitions(buf, channel):
    """Zahl der Pegelwechsel des Kanals im Fenster."""
    levels = _levels(buf, channel)
    return sum(a != b for a, b in zip(levels, levels[1:]))


def _frame(start, bits, values, inverted):
    """Frame aus den Bitwerten; ok nur bei 16 Bits und richtiger Prüfsumme."""
    word = 0
    for v in (values + [0] * FRAME_BITS)[:FRAME_BITS]:
        word = (word << 1) | v
    value = (word >> 5) & 0x7FF
    telemetry = bool((word >> 4) & 1)
    p = (value << 1) | int(telemetry)
    csum = (p ^ (p >> 4) ^ (p >> 8)) & 0xF
    if inverted:
        csum ^= 0xF
    ok = len(values) == FRAME_BITS and (word & 0xF) == csum
    return Frame(start, bits, value, telemetry, ok)


def frames(buf, channel, rate_hz, bit_us, inverted=False):
    """Alle vollständigen Pakete eines Kanals in einem Fenster.

    `buf` hat ein Byte je Abtastung, Bit `channel` ist der Kanal. Rückgabe ist
    eine Liste von Frame(start, bits, value, telemetry, ok), Zeiten in
    Abtastungen: `start` ist die erste Flanke des Pakets, `bits` je Bit
    (Dauer des aktiven Pegels, Abstand zum nächsten Bit; beim letzten Bit 0),
    `value` die 11 Bit des Motorwerts, `telemetry` das Telemetriebit und `ok`,
    ob das Paket 16 Bits hat und die Prüfsumme stimmt. Der Abstand zum
    nächsten Bit ist die Zeit vom Ende des aktiven Pegels bis zum Beginn des
    nächsten Bits. Bei invertiertem Signal ruht die Leitung auf high, der
    aktive Pegel ist low und die Prüfsumme ist umgekehrt. Pakete, vor oder
    nach denen keine Ruhe von 3 Bitdauern sichtbar ist (am Fensterrand
    abgeschnitten), zählen nicht; ein Kanal ohne Flanken liefert eine leere
    Liste, keine Ausnahme.
    """
    bit = bit_us * rate_hz / 1e6
    # 1 Abtastung Toleranz: Bitdauer und Flanken liegen auf ganzen Abtastungen
    rest = IDLE_BITS * bit - 1
    active = 0 if inverted else 1
    runs = _runs(_levels(buf, channel))
    out = []
    i = 0
    while i < len(runs):
        level, start, _ = runs[i]
        if level != active or i == 0 or runs[i - 1][2] < rest:
            i += 1
            continue
        bits, values, j, cut = [], [], i, False
        while True:
            if j + 1 >= len(runs):
                cut = True  # aktiver Pegel reicht bis ans Fensterende
                break
            a, g = runs[j][2], runs[j + 1][2]
            values.append(1 if a > bit / 2 else 0)
            if j + 2 >= len(runs) and g < rest:
                cut = True  # Ruhe reicht vielleicht über das Fenster hinaus
                break
            if g >= rest:
                bits.append((a, 0))  # letztes Bit: kein Abstand zum nächsten
                break
            bits.append((a, g))
            j += 2
        if cut:
            break  # hinter einem abgeschnittenen Paket kommt nichts mehr
        out.append(_frame(start, bits, values, inverted))
        i = j + 2
    return out


def check(bufs, rate_hz, protocol, tolerance=0.02, inverted=False, high=(0.35, 0.70)):
    """Prüft die vier Kanäle einer Aufnahme; Liste von (Name, bestanden, Soll, Ist).

    `bufs` ist die Liste der Fenster, `high` die Anteile des aktiven Pegels
    für 0- und 1-Bits (0.35 und 0.70 bei Timer-Ausgabe, 0.333 und 0.667 bei
    Bitbang); bei invertiertem Signal ist der aktive Pegel low, die Anteile
    gelten trotzdem für ihn. Je Kanal werden geprüft: Bitdauer im Mittel
    (± `tolerance`), Bitdauer einzeln (± `tolerance` plus 1 Abtastung),
    Pegelanteil für 0 und 1 (± `tolerance` plus 1 Abtastung), alle
    Prüfsummen und mindestens ein Paket je Fenster. Der gemeinsame Check
    "Gleichzeitig" vergleicht die Paket anfänge der vier Kanäle je Fenster;
    der grösste Abstand steht in der Ausgabe. Ein Kanal ohne Flanken oder
    ohne vollständige Pakete lässt alle seine Prüfungen scheitern, wirft
    aber keine Ausnahme.
    """
    if protocol not in BIT_US:
        raise ValueError(f"Protokoll {protocol} unbekannt, gültig sind {sorted(BIT_US)}")
    bit = BIT_US[protocol] * rate_hz / 1e6
    tol = tolerance * bit
    per_channel = []
    for ch in range(CHANNELS):
        per_window = [frames(b, ch, rate_hz, BIT_US[protocol], inverted) for b in bufs]
        edges = sum(_transitions(b, ch) for b in bufs)
        per_channel.append((per_window, edges))

    out = []
    names = ("Bitdauer Mittel", "Bitdauer einzeln", "High-Anteil 0", "High-Anteil 1",
             "Prüfsumme", "Pakete je Fenster")
    for ch in range(CHANNELS):
        m = ch + 1
        per_window, edges = per_channel[ch]
        allf = [f for fr in per_window for f in fr]
        if edges == 0 or not allf:
            ist = "keine Flanken" if edges == 0 else "keine vollständigen Pakete"
            soll = {
                "Bitdauer Mittel": f"{bit:.2f} Abtastungen ± {tolerance * 100:.0f} %",
                "Bitdauer einzeln": f"je ± {tolerance * 100:.0f} % + 1 Abtastung",
                "High-Anteil 0": f"{high[0]:g} × {bit:.2f} ± {tolerance * 100:.0f} % + 1 Abtastung",
                "High-Anteil 1": f"{high[1]:g} × {bit:.2f} ± {tolerance * 100:.0f} % + 1 Abtastung",
                "Prüfsumme": "alle richtig",
                "Pakete je Fenster": "mind. 1 je Fenster",
            }
            for name in names:
                out.append((f"M{m} {name}", False, soll[name], ist))
            continue
        durations = [a + g for f in allf for (a, g) in f.bits if g]
        if durations:
            mean = sum(durations) / len(durations)
            out.append((f"M{m} Bitdauer Mittel", abs(mean - bit) <= tol,
                        f"{bit:.2f} Abtastungen ± {tolerance * 100:.0f} %",
                        f"{mean:.2f} (n={len(durations)})"))
            worst = max(abs(d - bit) for d in durations)
            out.append((f"M{m} Bitdauer einzeln", worst <= tol + 1,
                        f"je ± {tolerance * 100:.0f} % + 1 Abtastung",
                        f"max. {worst:.2f} Abtastungen daneben"))
        else:
            out.append((f"M{m} Bitdauer Mittel", False, f"{bit:.2f} Abtastungen", "keine Bitdauern"))
            out.append((f"M{m} Bitdauer einzeln", False, "je ± 1 Abtastung", "keine Bitdauern"))
        for cls in (0, 1):
            nominal = high[cls] * bit
            acts = [a for f in allf for (a, _) in f.bits if (a > bit / 2) == (cls == 1)]
            soll = f"{high[cls]:g} × {bit:.2f} = {nominal:.2f} ± {tolerance * 100:.0f} % + 1 Abtastung"
            if not acts:
                out.append((f"M{m} High-Anteil {cls}", False, soll, f"keine {cls}-Bits"))
                continue
            worst = max(abs(a - nominal) for a in acts)
            out.append((f"M{m} High-Anteil {cls}", worst <= tol + 1, soll,
                        f"max. {worst:.2f} Abtastungen daneben (n={len(acts)})"))
        bad = sum(1 for f in allf if not f.ok)
        out.append((f"M{m} Prüfsumme", bad == 0, "alle richtig",
                    f"{bad} von {len(allf)} falsch" if bad else f"alle {len(allf)} richtig"))
        counts = [len(fr) for fr in per_window]
        out.append((f"M{m} Pakete je Fenster", all(c >= 1 for c in counts),
                    "mind. 1 je Fenster", ", ".join(map(str, counts))))

    soll = f"≤ {bit:.2f} Abtastungen (1 Bit)"
    missing = [ch + 1 for ch in range(CHANNELS) if not any(per_channel[ch][0])]
    if missing:
        ist = f"M{missing[0]} ohne Pakete" if len(missing) == 1 \
            else "ohne Pakete: " + ", ".join(f"M{m}" for m in missing)
        out.append(("Gleichzeitig", False, soll, ist))
    else:
        spreads = []
        for w in range(len(bufs)):
            starts = [sorted(f.start for f in per_channel[ch][0][w]) for ch in range(CHANNELS)]
            if not all(starts):
                continue
            for x in starts[0]:
                group = [x] + [min(starts[ch], key=lambda y: abs(y - x)) for ch in range(1, CHANNELS)]
                spreads.append(max(group) - min(group))
        if not spreads:
            out.append(("Gleichzeitig", False, soll, "keine gemeinsamen Pakete"))
        else:
            worst = max(spreads)
            out.append(("Gleichzeitig", worst <= bit, soll, f"grösster Abstand {worst} Abtastungen"))
    return out


def measure(rate_hz, windows):
    """Nimmt `windows` Fenster mit dem FX2-Logic-Analyzer auf.

    Lädt fx2_capture erst hier beim Messen, nicht beim Import des Moduls.
    """
    scripts = Path.home() / ".claude" / "skills" / "embedded-fw-spec" / "scripts"
    if str(scripts) not in sys.path:
        sys.path.insert(0, str(scripts))
    try:
        import fx2_capture
    except ImportError as e:
        raise BenchError(f"fx2_capture nicht gefunden unter {scripts}: {e}") from e
    try:
        return fx2_capture.capture(rate_hz, windows)
    except fx2_capture.BenchError as e:
        raise BenchError(str(e)) from e


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--protocol", type=int, required=True, choices=sorted(BIT_US))
    p.add_argument("--inverted", action="store_true", help="umgekehrtes Signal (Telemetrie)")
    p.add_argument("--high", default="0.35,0.70",
                   help="Anteil des aktiven Pegels für 0 und 1, z. B. 0.333,0.667 bei Bitbang")
    p.add_argument("--windows", type=int, default=4)
    p.add_argument("--rate", type=int, default=24_000_000, help="Abtastrate in Hz")
    p.add_argument("--evidence", metavar="TEST-ID", help="schreibt spec/evidence/<TEST-ID>/dshot.json")
    a = p.parse_args()
    try:
        high = tuple(float(x) for x in a.high.split(","))
        if len(high) != 2:
            raise ValueError
    except ValueError:
        p.error("--high braucht zwei Zahlen, z. B. 0.35,0.70")
    if a.windows < 1:
        p.error("--windows muss mindestens 1 sein")
    try:
        bufs = measure(a.rate, a.windows)
    except (BenchError, OSError) as e:
        print(f"AUFBAU: {e}")
        return 3
    except ValueError as e:
        p.error(str(e))
    checks = check(bufs, a.rate, a.protocol, inverted=a.inverted, high=high)
    passed = all(ok for _, ok, _, _ in checks)
    for name, ok, soll, ist in checks:
        print(f"{'PASS' if ok else 'FAIL'} {name}: Soll {soll}, Ist {ist}")
    result = dict(passed=passed, protocol=a.protocol, rate_hz=a.rate, inverted=a.inverted,
                  high=list(high), windows=len(bufs),
                  checks=[dict(name=n, ok=ok, soll=s, ist=i) for n, ok, s, i in checks])
    print(json.dumps(result, indent=1))
    if a.evidence:
        d = Path(__file__).resolve().parent.parent / "spec" / "evidence" / a.evidence
        d.mkdir(parents=True, exist_ok=True)
        (d / "dshot.json").write_text(json.dumps(result, indent=1) + "\n")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
