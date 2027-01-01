#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Verzögerung vom Knüppel zu den Motorwerten messen, nur lesend über MSP; geht mit Original und Rust.

NUR OHNE PROPELLER UND OHNE AKKU. Board still hinlegen, scharfschalten, Knüppel schnell bewegen. Gemessen wird ab
`rcData` im Flugcontroller; Funkstrecke und Motorregler sind nicht enthalten.

Aufruf: python3 hil/stick_latency.py <Seriennummer> <Sekunden> <csv>   |   python3 hil/stick_latency.py --auswerten <csv>...
"""
import csv
import struct
import sys
import time

from msp_flight import MOTOR, RC, Board

AXES = {"Roll": (0, (-1, -1, 1, 1)), "Nick": (1, (1, -1, 1, -1)), "Gier": (2, (1, -1, -1, 1)), "Gas": (3, (1, 1, 1, 1))}


def record(number, seconds, path):
    b = Board(number)
    b.s.timeout = 0.0005
    start = time.monotonic()
    armed_seen = 0
    with open(path, "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["art", "t", "w0", "w1", "w2", "w3"])
        while time.monotonic() - start < seconds:
            rc = struct.unpack("<4H", b.msp(RC)[:8])
            w.writerow(["rc", f"{time.monotonic() - start:.5f}", *rc])
            m = b.motors()
            w.writerow(["m", f"{time.monotonic() - start:.5f}", *m])
            if min(m) > 1000:
                armed_seen += 1
            f.flush()
    print("Proben scharf:", armed_seen)


def at(times, values, t):
    """Lineare Zwischenwerte; `times` steigend."""
    out, i = [], 0
    for x in t:
        while i + 1 < len(times) - 1 and times[i + 1] < x:
            i += 1
        span = times[i + 1] - times[i]
        out.append(values[i] + (values[i + 1] - values[i]) * (x - times[i]) / span if span else values[i])
    return out


def high(v, n):
    """Langsame Anteile (I-Regler, Ruhelage) abziehen: gleitendes Mittel über 2n+1 Werte."""
    s = [0.0]
    for x in v:
        s.append(s[-1] + x)
    return [v[i] - (s[min(len(v), i + n + 1)] - s[max(0, i - n)]) / (min(len(v), i + n + 1) - max(0, i - n)) for i in range(len(v))]


def evaluate(path):
    rows = list(csv.DictReader(open(path)))
    pick = lambda art: [[float(r[k]) for k in ("t", "w0", "w1", "w2", "w3")] for r in rows if r["art"] == art]
    rc, m = pick("rc"), pick("m")
    rc_t, m_t = [r[0] for r in rc], [r[0] for r in m]
    print(path, "Abstand rc", round(1000 * (rc_t[-1] - rc_t[0]) / len(rc), 1), "ms")
    for name, (ch, mix) in AXES.items():
        armed = [(r[0], sum(a * b for a, b in zip(mix, r[1:])) / 4) for r in m if min(r[1:]) > 1000]
        if len(armed) < 50:
            print(name, "zu wenig Proben")
            continue
        t, y = [a[0] for a in armed], high([a[1] for a in armed], 20)
        best = []
        stick = [r[1 + ch] for r in rc]
        for lag in range(-20, 121):
            x = high(at(rc_t, stick, [q - lag / 1000 for q in t]), 20)
            xx, yy = sum(a * a for a in x), sum(a * a for a in y)
            best.append((sum(a * b for a, b in zip(x, y)) / (xx * yy) ** 0.5 if xx > 0 and yy > 0 else 0.0, lag))
        c, lag = max(best)
        span = max(stick) - min(stick)
        print(f"{name}: Verzögerung {lag} ms (Übereinstimmung {c:.2f}, Knüppelweg {span:.0f})")


if __name__ == "__main__":
    if sys.argv[1] == "--auswerten":
        for p in sys.argv[2:]:
            evaluate(p)
    else:
        record(sys.argv[1], float(sys.argv[2]), sys.argv[3])
