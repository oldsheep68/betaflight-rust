#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Gasstösse aufzeichnen: Gaskanal, Motorwerte, Drehzahlen; nur lesend über MSP, geht mit Original und Rust.

NUR OHNE PROPELLER. Scharf schaltet und fliegt allein der Pilot am Sender, das Skript sendet keine Steuerbefehle.

Aufruf: python3 hil/throttle_step.py <Seriennummer> <Sekunden> <csv>
"""
import struct
import sys
import time

from msp_flight import MOTOR, RC, Board

MOTOR_TELEMETRY, STATUS_EX, ANALOG = 139, 150, 110


def request(cmd):
    return b"$M<" + bytes([0, cmd, cmd])


class Stream:
    """Mehrere Anfragen gleichzeitig offen halten: je Durchlauf des SERIAL-Tasks beantwortet das Board alle."""

    def __init__(self, port):
        self.port, self.buffer = port, b""

    def next(self):
        """Nächste Antwort als (Befehl, Daten); `None` nach 0,5 s ohne Antwort."""
        start = time.monotonic()
        while time.monotonic() - start < 0.5:
            at = self.buffer.find(b"$M>")
            if at >= 0 and len(self.buffer) >= at + 5:
                size, cmd = self.buffer[at + 3], self.buffer[at + 4]
                if len(self.buffer) >= at + 6 + size:
                    data = self.buffer[at + 5 : at + 5 + size]
                    self.buffer = self.buffer[at + 6 + size :]
                    return cmd, data
            self.buffer += self.port.read(max(1, self.port.in_waiting))
        return None


def main():
    number, seconds, path = sys.argv[1], float(sys.argv[2]), sys.argv[3]
    b = Board(number)
    b.s.timeout = 0.002
    stream, start = Stream(b.s), time.monotonic()
    rows, mv, load, gas, m = 0, 0, 0, 0, (0,) * 4
    wanted = request(RC) + request(MOTOR) + request(MOTOR_TELEMETRY)
    b.s.write(wanted * 2)
    with open(path, "w") as f:
        f.write("t,gas,m1,m2,m3,m4,r1,r2,r3,r4,i1,i2,i3,i4,mv,last\n")
        while time.monotonic() - start < seconds:
            answer = stream.next()
            if answer is None:
                b.s.write(wanted * 2)
                continue
            cmd, d = answer
            if cmd == RC:
                gas = struct.unpack_from("<H", d, 6)[0]
            elif cmd == MOTOR:
                m = struct.unpack_from("<4H", d)
            elif cmd == ANALOG:
                mv = struct.unpack_from("<H", d, 7)[0] * 10
            elif cmd == STATUS_EX:
                load = struct.unpack_from("<H", d, 11)[0]
            elif cmd == MOTOR_TELEMETRY:
                e = [struct.unpack_from("<IH", d, 1 + 13 * i) for i in range(min(4, d[0]))]
                row = [f"{time.monotonic() - start:.5f}", gas, *m, *(x[0] for x in e), *(x[1] for x in e), mv, load]
                f.write(",".join(map(str, row)) + "\n")
                rows += 1
                b.s.write(wanted + (request(ANALOG) + request(STATUS_EX) if rows % 50 == 0 else b""))
                if rows % 200 == 0:
                    f.flush()
    print("Zeilen", rows)


if __name__ == "__main__":
    main()
