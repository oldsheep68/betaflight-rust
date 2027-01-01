#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft das Barometer eines Boards mit Diagnose-Firmware (`baro_stats`) und zugleich den Gyro.

Aufruf: python3 hil/baro_check.py --seconds 60 --sensor DPS310 [--product JHEF405PRO] [--evidence <Test-ID>]
Exitcode 0: bestanden, 1: nicht bestanden, 3: Aufbau unvollständig.
"""

import argparse
import json
import re
import statistics
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fcport
import gyro_rate

NUMBERS = ("pressure_pa", "temp_centi", "samples", "bus_errors")


def query(session):
    session.link.send(b"baro_stats\n")
    fields = {}
    while len(fields) < 5:
        line = session._read_line()
        if line is None:
            raise gyro_rate.SetupDefect("keine Antwort auf baro_stats")
        if gyro_rate._is_error(line):
            raise gyro_rate.SetupDefect("Firmware kennt baro_stats nicht")
        match = re.fullmatch(r"(sensor|" + "|".join(NUMBERS) + r") = (\S+)", line.strip())
        if match:
            name, value = match.groups()
            fields[name] = value if name == "sensor" else int(value)
    fields["time"] = time.monotonic()
    return fields


def judge(readings, sensor, gyro_lost):
    first, last = readings[0], readings[-1]
    pressures = [r["pressure_pa"] for r in readings]
    temps = [r["temp_centi"] / 100 for r in readings]
    count = gyro_rate.wrapping_diff(last["samples"], first["samples"])
    rate = count / (last["time"] - first["time"])
    checks = [
        ("Baustein", last["sensor"] == sensor, sensor, last["sensor"]),
        ("Messwerte je s", rate >= 20, ">= 20", f"{rate:.1f}"),
        ("Busfehler", last["bus_errors"] == 0, "0", last["bus_errors"]),
        ("Druck", 85000 <= min(pressures) and max(pressures) <= 107000, "85000..107000 Pa",
         f"{min(pressures)}..{max(pressures)}"),
        ("Temperatur", 5 <= min(temps) and max(temps) <= 70, "5..70 °C", f"{min(temps)}..{max(temps)}"),
        ("Streuung", 0 < statistics.pstdev(pressures) < 30, "> 0 und < 30 Pa",
         f"{statistics.pstdev(pressures):.2f} Pa"),
        ("Gyro verloren", gyro_lost == 0, "0", gyro_lost),
    ]
    return [dict(name=n, ok=bool(ok), soll=str(s), ist=str(i)) for n, ok, s, i in checks]


def lost(first, second):
    """Kleinster Rückstand der DMA-Abschlüsse je Stand, wie in gyro_rate.judge."""
    behind = [min(gyro_rate.wrapping_diff(q["exti"], q["done"]) for q in stand) for stand in (first, second)]
    return behind[1] - behind[0]


def measure(link, seconds, sensor):
    session = gyro_rate.Session(link)
    try:
        session.enter()
        gyro_rate._wait_until_not_init(session)
        gyro_first = gyro_rate._take_stand(session)
        readings = [query(session)]
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            time.sleep(0.1)
            readings.append(query(session))
        gyro_second = gyro_rate._take_stand(session)
    finally:
        session.exit_noreboot()
    return judge(readings, sensor, lost(gyro_first, gyro_second)), readings, [gyro_first, gyro_second]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--seconds", type=float, default=60)
    p.add_argument("--sensor", default="DPS310")
    p.add_argument("--product", default="JHEF405PRO")
    p.add_argument("--wait", type=float, default=10)
    p.add_argument("--evidence")
    a = p.parse_args()
    try:
        port = fcport.find(product=a.product, wait=a.wait)
        link = gyro_rate.open_with_retry(port)
        try:
            checks, readings, gyro = measure(link, a.seconds, a.sensor)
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
        (d / "baro.json").write_text(json.dumps(dict(passed=passed, checks=checks, readings=readings, gyro=gyro), indent=1))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
