#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Videosender über MSP lesen und umstellen.

vtx_check.py <serial>                       nur lesen
vtx_check.py <serial> --set BAND KANAL      Band und Kanal im Betrieb setzen, ohne zu speichern
Leistung und Pit-Modus bleiben, wie sie sind.
"""
import glob
import struct
import sys
import time

import serial

VTX_CONFIG, SET_VTX_CONFIG, DEVICE_STATUS = 88, 89, 0x3004
KINDS = {3: "SmartAudio", 4: "Tramp", 5: "MSP", 255: "keiner"}


def crc8(data):
    crc = 0
    for byte in data:
        crc ^= byte
        for _ in range(8):
            crc = (crc << 1 ^ 0xD5 if crc & 0x80 else crc << 1) & 0xFF
    return crc


class Board:
    def __init__(self, key):
        ports = glob.glob(f"/dev/serial/by-id/*{key}*")
        if not key or len(ports) != 1:
            sys.exit(f"kein eindeutiges Board: {ports}")
        self.port = serial.Serial(ports[0], 115200, timeout=0.05, write_timeout=2)
        self.port.reset_input_buffer()

    def ask(self, cmd, payload=b""):
        """Anfrage mit MSP v2; None bei Fehler oder ohne Antwort."""
        body = struct.pack("<BHH", 0, cmd, len(payload)) + payload
        self.port.write(b"$X<" + body + bytes([crc8(body)]))
        data, end = b"", time.time() + 1
        while time.time() < end:
            data += self.port.read(256)
            at = data.find(b"$X")
            if at < 0 or len(data) < at + 8:
                continue
            _, got, size = struct.unpack("<BHH", data[at + 3 : at + 8])
            if len(data) < at + 9 + size:
                continue
            frame = data[at + 3 : at + 8 + size]
            if crc8(frame) != data[at + 8 + size]:
                sys.exit("Prüfsumme falsch")
            if got == cmd:
                return frame[5:] if data[at + 2 : at + 3] == b">" else None
            data = data[at + 9 + size :]
        return None

    def show(self):
        c = self.ask(VTX_CONFIG)
        kind, band, channel, power, pit, freq, ready = struct.unpack("<BBBBBHB", c[:8])
        print(f"{KINDS.get(kind, kind)}: Band {band} Kanal {channel} {freq} MHz, Leistungsstufe {power}, "
              f"Pit {pit}, bereit {ready}")
        s = self.ask(DEVICE_STATUS)
        print("Gerät meldet:", s.hex(" ") if s else "nichts")
        return band, channel, power, pit, freq, ready


if __name__ == "__main__":
    args = sys.argv[1:]
    board = Board(args[0])
    now = board.show()
    if "--set" in args:
        i = args.index("--set")
        band, channel = int(args[i + 1]), int(args[i + 2])
        # C: msp.c:3886, Band und Kanal als eine Zahl unter 64
        value = (band - 1) * 8 + channel - 1
        ok = board.ask(SET_VTX_CONFIG, struct.pack("<HBB", value, now[2], now[3]))
        print("gesetzt" if ok is not None else "abgelehnt")
        time.sleep(3)
        board.show()
