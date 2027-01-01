#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft den Analogwandler eines Boards mit Diagnose-Firmware (`adc_stats`) und zugleich den Gyro.

Ohne Akku liegen Akku- und Stromeingang nahe 0; geprüft werden Versorgung, Temperatur und der ungestörte Gyro.
Mit --battery VOLT wird die Akkuspannung mitgeprüft (Teiler 11, Abweichung bis 5 %).

Aufruf: python3 hil/adc_check.py --seconds 60 [--battery 0] [--evidence <Test-ID>]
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

NAMES = ("battery_raw", "current_raw", "rssi_raw", "vref_mv", "overruns", "core_c")


def query(session):
    session.link.send(b"adc_stats\n")
    fields = {}
    while len(fields) < len(NAMES):
        line = session._read_line()
        if line is None:
            raise gyro_rate.SetupDefect("keine Antwort auf adc_stats")
        if gyro_rate._is_error(line):
            raise gyro_rate.SetupDefect("Firmware kennt adc_stats nicht")
        match = re.fullmatch(r"(" + "|".join(NAMES) + r") = (-?\d+)", line.strip())
        if match:
            fields[match[1]] = int(match[2])
    return fields


def volts(reading):
    """C: voltageAdcToVoltage mit Skala 110, Teiler 10, Multiplikator 1"""
    return reading["battery_raw"] * reading["vref_mv"] * 11 / 4095 / 1000


def judge(readings, battery, gyro_lost):
    def span(name):
        values = [r[name] for r in readings]
        return min(values), max(values)

    vref, core, raw = span("vref_mv"), span("core_c"), [span(n) for n in NAMES[:3]]
    voltage = [volts(r) for r in readings]
    checks = [
        ("Versorgung", 3200 <= vref[0] and vref[1] <= 3400, "3200..3400 mV", vref),
        ("Versorgung ruhig", vref[1] - vref[0] <= 20, "<= 20 mV", vref[1] - vref[0]),
        ("Chiptemperatur", 15 <= core[0] and core[1] <= 85, "15..85 °C", core),
        ("Temperatur ruhig", core[1] - core[0] <= 10, "<= 10 °C", core[1] - core[0]),
        ("Rohwerte", all(high <= 4095 for _, high in raw), "<= 4095", raw),
        ("Akkuspannung", all(abs(v - battery) <= max(0.5, battery * 0.05) for v in voltage),
         f"{battery} V", f"{min(voltage):.2f}..{max(voltage):.2f}"),
        ("Verpasste Werte", readings[-1]["overruns"] == 0, "0", readings[-1]["overruns"]),
        ("Gyro verloren", gyro_lost == 0, "0", gyro_lost),
    ]
    return [dict(name=n, ok=bool(ok), soll=str(s), ist=str(i)) for n, ok, s, i in checks]


def measure(link, seconds, battery):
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
    lost = baro_check.lost(gyro_first, gyro_second)
    return judge(readings, battery, lost), readings, [gyro_first, gyro_second]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--seconds", type=float, default=60)
    p.add_argument("--battery", type=float, default=0)
    p.add_argument("--product", default="JHEF405PRO")
    p.add_argument("--wait", type=float, default=10)
    p.add_argument("--evidence")
    a = p.parse_args()
    try:
        port = fcport.find(product=a.product, wait=a.wait)
        link = gyro_rate.open_with_retry(port)
        try:
            checks, readings, gyro = measure(link, a.seconds, a.battery)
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
        (d / "adc.json").write_text(json.dumps(dict(passed=passed, checks=checks, readings=readings, gyro=gyro), indent=1))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
