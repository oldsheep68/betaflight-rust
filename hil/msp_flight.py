#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Scharfschalten, Gas, Entschärfen und Funkausfall am Board, der Sender ist `MSP_SET_RAW_RC`.

Die Motorwerte gehen dabei an die Motorpins: NUR OHNE AKKU ODER OHNE PROPELLER. Über 1 V am Akkueingang bricht das
Skript ab. `--setup` stellt den MSP-Empfänger und den Schalter AUX1 ein und speichert; vorher die Firmware sichern.

Aufruf: python3 hil/msp_flight.py <Seriennummer> [--setup]
"""
import argparse
import glob
import re
import struct
import sys
import time

import serial

SETUP = ["feature -RX_SERIAL", "feature RX_MSP", "aux 0 0 0 1700 2100 0 0", "set motor_pwm_protocol = DSHOT300"]
STATUS, MOTOR, RC, SET_RC, ACC_CAL = 101, 104, 105, 200, 205


class Board:
    def __init__(self, number):
        self.number = number
        self.open()

    def open(self):
        for _ in range(60):
            found = glob.glob(f"/dev/serial/by-id/*{self.number}*")
            if len(found) == 1:
                try:
                    self.s = serial.Serial(found[0], 115200, timeout=0.01, write_timeout=2)
                    return
                except OSError:
                    pass
            time.sleep(0.2)
        raise SystemExit("Board nicht gefunden")

    def msp(self, cmd, data=b""):
        check = len(data) ^ cmd
        for b in data:
            check ^= b
        self.s.write(b"$M<" + bytes([len(data), cmd]) + data + bytes([check]))
        got, start = b"", time.monotonic()
        while time.monotonic() - start < 0.5:
            got += self.s.read(256)
            m = re.search(rb"\$M([>!])(.)" + re.escape(bytes([cmd])), got, re.S)
            if m and len(got) >= m.end() + m[2][0] + 1:
                if m[1] == b"!":
                    raise RuntimeError(f"MSP {cmd} abgelehnt")
                return got[m.end() : m.end() + m[2][0]]
        raise RuntimeError(f"keine Antwort auf MSP {cmd}")

    def cli(self, commands, end):
        """Befehle ausführen; `end` verlässt die Befehlszeile."""
        self.s.write(b"#\n")
        time.sleep(0.4)
        self.s.reset_input_buffer()
        out = ""
        for c in commands:
            self.s.write(c.encode() + b"\n")
            got, start = b"", time.monotonic()
            while time.monotonic() - start < 3 and not got.endswith(b"\n# "):
                got += self.s.read(4096)
            out += got.decode(errors="replace")
        self.s.write(end.encode() + b"\n")
        time.sleep(0.5)
        return out

    def motors(self):
        return struct.unpack("<4H", self.msp(MOTOR)[:8])

    def state(self):
        """(scharf, Sperren)"""
        d = self.msp(STATUS)
        extra = d[15]
        return bool(d[6] & 1), struct.unpack("<I", d[17 + extra : 21 + extra])[0]

    def sticks(self, throttle=1000, arm=False, roll=1500):
        self.msp(SET_RC, struct.pack("<8H", roll, 1500, throttle, 1500, 2000 if arm else 1000, 1000, 1000, 1000))


def fly(b, seconds, **sticks):
    """Sendet so lange Kanäle wie ein Sender mit rund 50 Hz; liefert die letzten Motorwerte."""
    end = time.monotonic() + seconds
    motors = b.motors()
    while time.monotonic() < end:
        b.sticks(**sticks)
        motors = b.motors()
        time.sleep(0.015)
    return motors


def checks(b):
    """Liste von (Name, bestanden, gemessen)."""
    out = []

    def check(name, ok, got):
        out.append((name, ok, got))
        print("ok    " if ok else "FEHLER", name, got)

    b.msp(ACC_CAL)
    motors = fly(b, 7)
    armed, locks = b.state()
    check("unscharf: keine Sperre, Motoren aus", not armed and locks == 0 and set(motors) == {1000}, (armed, hex(locks), motors))
    motors = fly(b, 0.7, arm=True)
    check("scharf: Motoren im Leerlauf", b.state()[0] and min(motors) > 1000 and max(motors) < 1150, motors)
    low = motors
    motors = fly(b, 0.5, arm=True, throttle=1300)
    check("Gas hebt alle Motoren", min(motors) > max(low), motors)
    motors = fly(b, 0.3, arm=True, throttle=1300, roll=1700)
    # Motoren: 1 hinten rechts, 2 vorne rechts, 3 hinten links, 4 vorne links
    check("Rollen nach rechts hebt links", min(motors[2:]) > max(motors[:2]), motors)
    motors = fly(b, 0.3, arm=False, throttle=1300)
    check("Schalter aus stoppt", not b.state()[0] and set(motors) == {1000}, motors)

    fly(b, 0.5)
    fly(b, 0.7, arm=True)
    motors = fly(b, 1.5, arm=True, throttle=1300)
    armed = b.state()[0]
    start = time.monotonic()
    stopped = None
    while time.monotonic() - start < 6:
        if set(b.motors()) == {1000}:
            stopped = time.monotonic() - start
            break
    ok = armed and min(motors) > 1100 and stopped is not None and not b.state()[0]
    check("Funkausfall stoppt und entschärft", ok, f"nach {stopped and round(stopped, 2)} s")
    motors = fly(b, 1.5, arm=True, throttle=1300)
    check("Funk zurück, Schalter noch an: bleibt aus", not b.state()[0] and set(motors) == {1000}, motors)
    fly(b, 1.5)
    motors = fly(b, 0.7, arm=True)
    check("nach Schalter aus wieder scharf", b.state()[0] and min(motors) > 1000, motors)
    fly(b, 0.3)
    return out


def main():
    p = argparse.ArgumentParser()
    p.add_argument("serial")
    p.add_argument("--setup", action="store_true")
    a = p.parse_args()
    b = Board(a.serial)
    if a.setup:
        b.cli(SETUP, "save")
        b.s.close()
        time.sleep(3)
        b.open()
    # Die Befehlszeile sperrt das Scharfschalten bis zum Neustart, auch im Original (cli.c:9169).
    text = b.cli(["status", "fc_stats", "fc_stats"], "exit")
    volts = float(re.search(r"Voltage: ([\d.]+)( \* 0.01)?", text)[1])
    print(*[x.strip() for x in text.splitlines() if re.match(r"CPU|Voltage|Arming|motor", x)], sep=" | ")
    if volts > 1:
        sys.exit("Am Akkueingang liegt Spannung, Abbruch")
    b.s.close()
    time.sleep(3)
    b.open()
    out = checks(b)
    sys.exit(0 if all(ok for _, ok, _ in out) else 1)


if __name__ == "__main__":
    main()
