#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft Flash-Speicher und OSD-Baustein eines Boards mit Diagnose-Firmware (`flash_test`) und zugleich den Gyro.

Die Firmware beschreibt nur den letzten Sektor, und nur wenn er leer ist; danach löscht sie ihn wieder.

Aufruf: python3 hil/flash_check.py [--jedec EF4017] [--size-kib 8192] [--no-osd] [--product JHEF405PRO] [--evidence <Test-ID>]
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

NUMBERS = ("jedec", "size_kib", "osd", "pages", "errors", "bus_errors", "program_ms", "erase_ms")


def query(session):
    session.link.send(b"flash_test\n")
    fields = {}
    while len(fields) < len(NUMBERS) + 1:
        line = session._read_line()
        if line is None:
            raise gyro_rate.SetupDefect("keine Antwort auf flash_test")
        if gyro_rate._is_error(line):
            raise gyro_rate.SetupDefect("Firmware kennt flash_test nicht")
        match = re.fullmatch(r"(state|" + "|".join(NUMBERS) + r") = (\S+)", line.strip())
        if match:
            name, value = match.groups()
            fields[name] = value if name == "state" else int(value)
    return fields


def start(session):
    session.link.send(b"flash_test start\n")
    while (line := session._read_line()) is not None:
        if line.strip() == "start = OK":
            return
    raise gyro_rate.SetupDefect("flash_test start nicht bestätigt")


def judge(result, jedec, size_kib, osd, gyro_lost):
    checks = [
        ("Kennung", result["jedec"] == jedec, f"{jedec:06X}", f"{result['jedec']:06X}"),
        ("Grösse", result["size_kib"] == size_kib, f"{size_kib} KiB", result["size_kib"]),
        ("Ablauf", result["state"] == "DONE", "DONE", result["state"]),
        ("Seiten", result["pages"] == 256, "256", result["pages"]),
        ("Falsche Bytes", result["errors"] == 0, "0", result["errors"]),
        ("Busfehler", result["bus_errors"] == 0, "0", result["bus_errors"]),
        ("Schreibzeit", 1 <= result["program_ms"] <= 2000, "1..2000 ms", result["program_ms"]),
        # Ein beschriebener Block braucht mindestens einige ms; 0 hiesse, dass die Bereitmeldung nicht stimmt.
        ("Löschzeit", 5 <= result["erase_ms"] <= 5000, "5..5000 ms", result["erase_ms"]),
        ("Gyro verloren", gyro_lost == 0, "0", gyro_lost),
    ]
    if osd:
        checks.append(("OSD (OSDM)", result["osd"] == 0x1B, "27", result["osd"]))
    return [dict(name=n, ok=bool(ok), soll=str(s), ist=str(i)) for n, ok, s, i in checks]


def measure(link, jedec, size_kib, osd, limit_s=60):
    session = gyro_rate.Session(link)
    try:
        session.enter()
        gyro_rate._wait_until_not_init(session)
        gyro_first = gyro_rate._take_stand(session)
        start(session)
        end = time.monotonic() + limit_s
        while True:
            time.sleep(0.1)
            result = query(session)
            if result["state"] in ("DONE", "NOT_EMPTY", "FAILED", "NONE") or time.monotonic() > end:
                break
        gyro_second = gyro_rate._take_stand(session)
    finally:
        session.exit_noreboot()
    return judge(result, jedec, size_kib, osd, baro_check.lost(gyro_first, gyro_second)), result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--jedec", type=lambda s: int(s, 16), default=0xEF4017)
    p.add_argument("--size-kib", type=int, default=8192)
    p.add_argument("--no-osd", action="store_true")
    p.add_argument("--product", default="JHEF405PRO")
    p.add_argument("--wait", type=float, default=10)
    p.add_argument("--evidence")
    a = p.parse_args()
    try:
        link = gyro_rate.open_with_retry(fcport.find(product=a.product, wait=a.wait))
        try:
            checks, result = measure(link, a.jedec, a.size_kib, not a.no_osd)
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
        (d / "flash.json").write_text(json.dumps(dict(passed=passed, checks=checks, result=result), indent=1))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
