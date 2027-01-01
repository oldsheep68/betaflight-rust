#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft die Ausgabe des Messprogramms `io_test` auf dem JHEF435 (T-1794).

Aufruf: ``python3 hil/io_check.py <port|datei>``

Liest bis zu 10 s bis zum zweiten ``end``, prüft den letzten
vollständigen Block und endet mit 0 (alles in Ordnung) oder 1
(Verstösse gefunden). Die Auswertung ist die reine Funktion
``check(text) -> list[str]``.

Grenzen: drei ``tx``- und fünf ``rx``-Zeilen mit ``good`` = 32, alle
Fehlerzähler 0; ``frame`` (Rahmenlänge in Hundertstel Bit) 1000, 1100
und 1200 je nach Format, ±5; ``vdda`` 3150..3450; ``vref`` 1350..1600;
``ts`` 1400..1900 (etwa -10 bis 90 °C); ``over`` = 0; ``a0``, ``a1``
0..4095.
"""

import os
import re
import stat
import sys
import time

TIMEOUT_S = 10.0

TX_RE = re.compile(r"tx (8N1|8E1|8E2) good=(\d+) bad=(\d+) parity=(\d+) stop=(\d+) frame=(\d+)")
RX_RE = re.compile(r"rx (8N1|8E1|8E2) half=([01]) good=(\d+) bad=(\d+) lost=(\d+) level=(\d+)")
FRAME = {"8N1": 1000, "8E1": 1100, "8E2": 1200}
TX_WANT = ["8N1", "8E1", "8E2"]
RX_WANT = [("8N1", "1"), ("8E1", "1"), ("8E2", "1"), ("8N1", "0"), ("8E2", "0")]
BYTES = 32
ADC_RE = re.compile(r"adc ok a0=(\d+) a1=(\d+) ts=(\d+) vref=(\d+) vdda=(\d+) over=(\d+)")


def check(text: str) -> list[str]:
    """Prüft den letzten vollständigen Block; gibt die Verstösse zurück."""
    blocks = []
    current = []
    for line in text.split("\n"):
        line = line.strip()
        if line == "end":
            if current:
                blocks.append(current)
            current = []
        elif line:
            current.append(line)
    if not blocks:
        return ["kein vollständiger Block gefunden"]
    block = blocks[-1]
    violations = []
    adc_lines = [l for l in block if l.startswith("adc ")]
    if len(adc_lines) != 1:
        violations.append(f"erwarte 1 adc-Zeile, habe {len(adc_lines)}")
    seen_tx, seen_rx = [], []
    for line in block:
        if not line.startswith(("tx ", "rx ")):
            continue
        tx, rx = TX_RE.fullmatch(line), RX_RE.fullmatch(line)
        if tx:
            name, good, bad, parity, stop, frame = tx.groups()
            seen_tx.append(name)
            errors = {"bad": bad, "parity": parity, "stop": stop}
            if abs(int(frame) - FRAME[name]) > 5:
                violations.append(f"tx {name}: frame={frame}, erwartet {FRAME[name]}")
        elif rx:
            name, half, good, bad, lost, level = rx.groups()
            seen_rx.append((name, half))
            errors = {"bad": bad, "lost": lost, "level": level}
        else:
            violations.append(f"Zeile mit Fehler: {line}")
            continue
        where = " ".join(line.split()[:2])
        if int(good) != BYTES:
            violations.append(f"{where}: good={good}, erwartet {BYTES}")
        for key, value in errors.items():
            if int(value) != 0:
                violations.append(f"{where}: {key}={value}, erwartet 0")
    if seen_tx != TX_WANT:
        violations.append(f"tx-Zeilen {seen_tx}, erwartet {TX_WANT}")
    if seen_rx != RX_WANT:
        violations.append(f"rx-Zeilen {seen_rx}, erwartet {RX_WANT}")
    for line in adc_lines:
        if line == "adc fehler":
            violations.append("adc fehler")
            continue
        m = ADC_RE.fullmatch(line)
        if not m:
            violations.append(f"unlesbare adc-Zeile: {line}")
            continue
        a0, a1, ts, vref, vdda, over = map(int, m.groups())
        if not 0 <= a0 <= 4095:
            violations.append(f"a0={a0} ausserhalb 0..4095")
        if not 0 <= a1 <= 4095:
            violations.append(f"a1={a1} ausserhalb 0..4095")
        if not 1400 <= ts <= 1900:
            violations.append(f"ts={ts} ausserhalb 1400..1900")
        if not 1350 <= vref <= 1600:
            violations.append(f"vref={vref} ausserhalb 1350..1600")
        if not 3150 <= vdda <= 3450:
            violations.append(f"vdda={vdda} ausserhalb 3150..3450")
        if over != 0:
            violations.append(f"over={over}, erwartet 0")
    return violations


def _read_until_second_end(link, timeout: float) -> str:
    """Liest Zeilen, bis zwei ``end`` gesehen wurden oder die Zeit abläuft."""
    text = ""
    ends = 0
    deadline = time.monotonic() + timeout
    while ends < 2 and time.monotonic() < deadline:
        line = link.readline()
        if not line:
            continue
        text += line.decode("utf-8", errors="replace")
        if line.strip() == b"end":
            ends += 1
    return text


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__)
        return 1
    source = sys.argv[1]
    if stat.S_ISCHR(os.stat(source).st_mode):
        import serial

        with serial.Serial(source, 115200, timeout=0.1) as link:
            text = _read_until_second_end(link, TIMEOUT_S)
    else:
        with open(source, encoding="utf-8") as f:
            text = f.read()
    print(text, end="")
    violations = check(text)
    for v in violations:
        print(f"FEHLER: {v}")
    if violations:
        print("NICHT BESTANDEN")
        return 1
    print("BESTANDEN")
    return 0


if __name__ == "__main__":
    sys.exit(main())
