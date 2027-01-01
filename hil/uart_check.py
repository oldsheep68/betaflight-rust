#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft die seriellen Schnittstellen eines Boards mit Diagnose-Firmware (`uart_test`) und zugleich den Gyro.

Jede Schnittstelle sendet im Eindrahtbetrieb und hört sich selbst zu, ohne Kabel. An den TX-Pins darf nichts hängen,
was auf Zeichen reagiert. Pins, Stecker und die RX-Pins sind damit nicht geprüft.

Aufruf: python3 hil/uart_check.py --ports 1,2,3,4,6 --runs 20 [--evidence <Test-ID>]
Exitcode 0: bestanden, 1: nicht bestanden, 3: Aufbau unvollständig.
"""

import argparse
import json
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import baro_check
import fcport
import gyro_rate

FIELDS = ("bytes", "missing", "wrong", "lost", "off_permille")
# Summe der Durchgänge in crates/bf-fw-stm32/src/uart.rs (TEST_RUNS)
BYTES = 64 + 512 + 512 + 1200 + 1200 + 1200
MAX_OFF = 5


def query(session):
    """Anzahl der Selbsttests und je Schnittstelle die Werte oder None"""
    session.link.send(b"uart_test\n")
    runs, ports = None, {}
    while runs is None or len(ports) < 6:
        line = session._read_line()
        if line is None:
            raise gyro_rate.SetupDefect("keine Antwort auf uart_test")
        if gyro_rate._is_error(line):
            raise gyro_rate.SetupDefect("Firmware kennt uart_test nicht")
        line = line.strip()
        if match := re.fullmatch(r"runs = (\d+)", line):
            runs = int(match[1])
        elif match := re.fullmatch(r"uart([1-6]) = (NONE|\d+(?:,\d+){4})", line):
            values = None if match[2] == "NONE" else dict(zip(FIELDS, map(int, match[2].split(","))))
            ports[int(match[1])] = values
    return runs, ports


def judge(results, expected, gyro_lost):
    checks = []
    for port in range(1, 7):
        seen = [r[port] for r in results]
        if port not in expected:
            checks.append((f"UART{port}", all(v is None for v in seen), "nicht vorhanden", seen[-1]))
            continue
        good = [v for v in seen if v and v["bytes"] == BYTES and not (v["missing"] or v["wrong"] or v["lost"])
                and v["off_permille"] <= MAX_OFF]
        worst = max((v for v in seen if v), key=lambda v: (v["missing"] + v["wrong"] + v["lost"], v["off_permille"]),
                    default=None)
        checks.append((f"UART{port}", len(good) == len(seen), f"{len(seen)}x {BYTES} Bytes fehlerfrei, <= {MAX_OFF} Promille",
                       f"{len(good)}x, schlechtester {worst}"))
    checks.append(("Gyro verloren", gyro_lost == 0, "0", gyro_lost))
    return [dict(name=n, ok=bool(ok), soll=str(s), ist=str(i)) for n, ok, s, i in checks]


def measure(link, runs, expected):
    session = gyro_rate.Session(link)
    results = []
    try:
        session.enter()
        gyro_rate._wait_until_not_init(session)
        gyro_first = gyro_rate._take_stand(session)
        done, _ = query(session)
        for _ in range(runs):
            session.link.send(b"uart_test start\n")
            deadline = time.monotonic() + 8
            while True:
                now, ports = query(session)
                if now > done:
                    break
                if time.monotonic() > deadline:
                    raise gyro_rate.SetupDefect("Selbsttest endet nicht")
                time.sleep(0.1)
            done = now
            results.append(ports)
        gyro_second = gyro_rate._take_stand(session)
    finally:
        session.exit_noreboot()
    lost = baro_check.lost(gyro_first, gyro_second)
    return judge(results, expected, lost), results, [gyro_first, gyro_second]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--runs", type=int, default=20)
    p.add_argument("--ports", default="1,2,3,4,6")
    p.add_argument("--product", default="JHEF405PRO")
    p.add_argument("--wait", type=float, default=10)
    p.add_argument("--evidence")
    a = p.parse_args()
    expected = {int(x) for x in a.ports.split(",")}
    try:
        link = gyro_rate.open_with_retry(fcport.find(product=a.product, wait=a.wait))
        try:
            checks, results, gyro = measure(link, a.runs, expected)
        finally:
            link.close()
    except (gyro_rate.SetupDefect, fcport.NoPort, OSError) as e:
        print(f"AUFBAU: {e}")
        return 3
    passed = all(c["ok"] for c in checks)
    for c in checks:
        print(f"{'ok    ' if c['ok'] else 'FEHLER'} {c['name']}: soll {c['soll']}, ist {c['ist']}")
    print("BESTANDEN" if passed else "NICHT BESTANDEN")
    if a.evidence:
        d = Path(__file__).resolve().parent.parent / "spec" / "evidence" / a.evidence
        d.mkdir(parents=True, exist_ok=True)
        (d / "uart.json").write_text(json.dumps(dict(passed=passed, checks=checks, results=results, gyro=gyro), indent=1))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
