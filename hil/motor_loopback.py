#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft die Motorausgabe des BETAFPVG473 mit dem Testprogramm `motor_loopback`.

Der Chip liest die Pegel seiner Motorpins selbst mit (8 MHz); hier werden daraus Pakete. Geprüft wird wie bei einer
Aufnahme des Logic Analyzers (`dshot_check.check`), dazu die Werte 48 bis 51 an Motor 1 bis 4 und die Dauer der
Aufnahme. Ein verlorener Abtastwert verlängert die Dauer.

NUR OHNE AKKU UND OHNE MOTOREN.

Aufruf: python3 hil/motor_loopback.py <Teil des Namens unter /dev/serial/by-id> [--windows 4] [--evidence <Test-ID>]
"""

import argparse
import json
import sys
import time
from itertools import groupby
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dshot_check

RATE = 8_000_000
SAMPLES = 2000
CYCLES = SAMPLES * 21
MODES = [(150, False, "1"), (300, False, "3"), (600, False, "6"), (150, True, "a"), (300, True, "b"), (600, True, "c")]
VALUES = [48, 49, 50, 51]


def parse(line):
    """`W <Zyklen> <Abtastwerte>` in (Zyklen, Bytes mit D0 bis D3 = Motor 1 bis 4)."""
    kind, cycles, samples = line.split()
    if kind != "W" or len(samples) != SAMPLES:
        raise ValueError(f"unvollständige Zeile: {len(samples)} Werte")
    return int(cycles), bytes(int(c, 16) for c in samples)


def released(buf, protocol):
    """Mit Telemetrie ist der Pin zwischen den Paketen Eingang mit Pull-up. Ein ESC ohne Strom zieht ihn trotzdem auf
    low (am Board gemessen: Pull-up gesetzt, Pegel 0). Low über drei Bitdauern kommt in keinem Paket vor und gilt
    darum als Ruhe; im Paket dauert low höchstens zwei Drittel einer Bitdauer."""
    rest = dshot_check.IDLE_BITS * dshot_check.BIT_US[protocol] * RATE / 1e6
    out = bytearray(buf)
    for ch in range(dshot_check.CHANNELS):
        pos = 0
        for level, run in groupby(buf, lambda b: b >> ch & 1):
            n = len(list(run))
            if not level and n >= rest:
                for i in range(pos, pos + n):
                    out[i] |= 1 << ch
            pos += n
    return bytes(out)


def judge(windows, protocol, inverted):
    """Liste von (Name, bestanden, Soll, Ist) für die Aufnahmen eines Protokolls."""
    bufs = [released(b, protocol) if inverted else b for _, b in windows]
    out = dshot_check.check(bufs, RATE, protocol, inverted=inverted, high=(1 / 3, 2 / 3))
    slow = [c for c, _ in windows]
    # oben Zeit für Einrichtung und Abfrage
    out.append(("Dauer der Aufnahme", all(CYCLES - 100 <= c <= CYCLES + 1500 for c in slow), f"{CYCLES} Zyklen", slow))
    for ch, want in enumerate(VALUES):
        got = [f.value for b in bufs for f in dshot_check.frames(b, ch, RATE, dshot_check.BIT_US[protocol], inverted)]
        out.append((f"M{ch + 1} Wert", bool(got) and set(got) == {want}, want, sorted(set(got))))
    return out


def measure(name, command, windows):
    import serial  # nur hier nötig

    def connect():
        end = time.time() + 15
        while time.time() < end:
            ports = [p for p in Path("/dev/serial/by-id").glob("*") if name in p.name]
            if len(ports) == 1:
                try:
                    return serial.Serial(str(ports[0]), 115200, timeout=2, write_timeout=2)
                except OSError:
                    pass
            time.sleep(0.2)
        raise SystemExit("AUFBAU: Board meldet sich nicht")

    with connect() as s:
        s.write(b"N")
        time.sleep(0.3)
    time.sleep(1.0)
    with connect() as s:
        time.sleep(0.3)
        s.reset_input_buffer()
        s.write(command.encode())
        if s.readline().strip() != b"OK":
            raise SystemExit("Motorausgabe liess sich nicht einrichten")
        out = []
        for _ in range(windows):
            s.write(b"M")
            out.append(parse(s.readline().decode()))
        return out


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("port")
    p.add_argument("--windows", type=int, default=4)
    p.add_argument("--evidence")
    a = p.parse_args()
    result = []
    for protocol, inverted, command in MODES:
        windows = measure(a.port, command, a.windows)
        checks = judge(windows, protocol, inverted)
        bad = [c for c in checks if not c[1]]
        print(f"DShot{protocol}{' mit Telemetrie' if inverted else ''}: {len(checks) - len(bad)} von {len(checks)}")
        for name, _, soll, ist in bad:
            print(f"  FAIL {name}: Soll {soll}, Ist {ist}")
        result.append(dict(protocol=protocol, telemetry=inverted, checks=[list(map(str, c)) for c in checks],
                           samples=["".join(f"{x:x}" for x in b) for _, b in windows]))
    if a.evidence:
        d = Path(__file__).resolve().parent.parent / "spec" / "evidence" / a.evidence
        d.mkdir(parents=True, exist_ok=True)
        (d / "motor_loopback.json").write_text(json.dumps(result, indent=1) + "\n")
    return int(any(c[1] != "True" for r in result for c in r["checks"]))


if __name__ == "__main__":
    sys.exit(main())
