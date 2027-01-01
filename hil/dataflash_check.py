#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft den Datenspeicher der Aufzeichnung am Board über MSP: Übersicht, Lesen (roh und gepackt), Löschen.

Aufruf: dataflash_check.py <port> summary | read <adresse> <länge> | speed <kB> | erase
`erase` löscht die Aufzeichnungen auf dem Board. Exitcode 1 bei falscher Antwort.
"""
import struct
import sys
import time


def request(ser, cmd, payload=b"", timeout=3.0):
    head = bytes([len(payload), cmd])
    crc = 0
    for b in head + payload:
        crc ^= b
    ser.write(b"$M<" + head + payload + bytes([crc]))
    end = time.monotonic() + timeout

    def take(n):
        buf = b""
        while len(buf) < n:
            buf += ser.read(n - len(buf))
            if time.monotonic() > end:
                raise SystemExit(f"FEHLER keine vollständige Antwort auf {cmd}: {buf[:40]!r}")
        return buf

    start = take(3)
    if start != b"$M>":
        raise SystemExit(f"FEHLER Antwort beginnt mit {start!r}")
    size, got = take(2)
    body = bytes([size, got])
    if size == 255:
        extra = take(2)
        body += extra
        size = struct.unpack("<H", extra)[0]
    data = take(size)
    crc = 0
    for b in body + data:
        crc ^= b
    if got != cmd or take(1)[0] != crc:
        raise SystemExit("FEHLER falscher Befehl oder falsche Prüfsumme")
    return data


def summary(ser):
    flags, sectors, total, used = struct.unpack("<BIII", request(ser, 70))
    return {"bereit": flags & 1, "vorhanden": flags >> 1 & 1, "sektoren": sectors, "grösse": total, "belegt": used}


def read(ser, address, length):
    data = request(ser, 71, struct.pack("<IHB", address, length, 0))
    got, size, kind = struct.unpack("<IHB", data[:7])
    if got != address or kind != 0 or size != len(data) - 7:
        raise SystemExit(f"FEHLER Kopf {got} {size} {kind}")
    return data[7:]


def main(argv):
    import serial

    with serial.Serial(argv[0], 115200, timeout=0.1, write_timeout=3) as ser:
        ser.reset_input_buffer()
        if argv[1] == "summary":
            print(summary(ser))
        elif argv[1] == "read":
            print(read(ser, int(argv[2]), int(argv[3])))
        elif argv[1] == "speed":
            start, address, end = time.monotonic(), 0, int(argv[2]) * 1024
            while address < end:
                address += len(read(ser, address, 4096))
            print(f"{address} Bytes, {address / (time.monotonic() - start) / 1024:.1f} kB/s")
        elif argv[1] == "erase":
            request(ser, 72)
            start = time.monotonic()
            time.sleep(0.2)
            busy = 0
            while not summary(ser)["bereit"]:
                busy += 1
                if time.monotonic() - start > 200:
                    raise SystemExit("FEHLER Löschen wird nicht fertig")
                time.sleep(0.25)
            print(f"gelöscht in {time.monotonic() - start:.1f} s, {busy} Abfragen während des Löschens beantwortet")
            print(summary(ser))
        else:
            raise SystemExit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
