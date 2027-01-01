#!/usr/bin/env python3
"""Erzeugt ein F405-Konfigurationsabbild aus contracts/pg, unabhängig vom Rust-Code, prüft oder vergleicht.

  make_image.py write <ausgabe.bin> [seed]   Vorlagen-Gruppen mit Standardwerten, übrige mit Zufallsbytes
  make_image.py check <abbild.bin>           Kopf, Datensätze und CRC prüfen; Exitcode 1 bei Fehler
  make_image.py compare <c.bin> <rust.bin>   jede Gruppe aus c.bin muss in rust.bin gleich vorhanden sein;
                                             zusätzliche Gruppen und andere Reihenfolge sind erlaubt
"""
import random
import struct
import sys
import tomllib
from pathlib import Path

PG = Path(__file__).resolve().parents[1] / "contracts/pg"


def crc16(data, crc=0xFFFF):
    for x in data:
        crc ^= x << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


def write(out, seed):
    rnd = random.Random(seed)
    img = bytearray([178, 0xBE])
    for p in tomllib.loads((PG / "index.toml").read_text())["pg"]:
        d = tomllib.loads(next(PG.glob(f"{p['pgn']:04d}-*.toml")).read_text())
        size = p["length"] * p["element_size"]
        data = bytes.fromhex(d["reset_bytes"]) if p["reset"] == "template" else bytes(size) if p["reset"] == "zero" else rnd.randbytes(size)
        assert len(data) == size == d["total_size"], p["name"]
        img += struct.pack("<HHBB", size + 6, p["pgn"], p["version"], 0) + data
    img += b"\0\0"
    img += struct.pack(">H", crc16(img) ^ 0xFFFF)
    out.write_bytes(img.ljust(16384, b"\xff"))
    print("Nutzlänge", len(img))


def check(path):
    d, p, groups = path.read_bytes(), 2, {}
    if d[:2] != bytes([178, 0xBE]):
        sys.exit("Kopf falsch")
    while (size := struct.unpack_from("<H", d, p)[0]):
        if size < 6 or p + size + 4 > len(d):
            sys.exit(f"Datensatz bei {p} falsch")
        pgn, version, flags = struct.unpack_from("<HBB", d, p + 2)
        if pgn in groups:
            sys.exit(f"Gruppe {pgn} doppelt")
        groups[pgn] = (version, flags, d[p + 6:p + size])
        p += size
    if crc16(d[:p + 4]) != 0x1D0F:
        sys.exit("CRC falsch")
    print(len(groups), "Gruppen, Nutzlänge", p + 4)
    return groups


def compare(reference, other):
    a, b = check(reference), check(other)
    bad = [k for k in a if a[k] != b.get(k)]
    for k in bad:
        print(f"Gruppe {k}:", "fehlt" if k not in b else "Inhalt oder Version verschieden")
    print("zusätzlich:", sorted(b.keys() - a.keys()) or "nichts")
    if bad or not a:
        sys.exit(f"{len(bad)} Gruppen weichen ab")
    print("alle", len(a), "Gruppen gleich")


if sys.argv[1:2] == ["write"]:
    write(Path(sys.argv[2]), int(sys.argv[3]) if len(sys.argv) > 3 else 1)
elif sys.argv[1:2] == ["check"]:
    check(Path(sys.argv[2]))
elif sys.argv[1:2] == ["compare"] and len(sys.argv) == 4:
    compare(Path(sys.argv[2]), Path(sys.argv[3]))
else:
    sys.exit(__doc__)
