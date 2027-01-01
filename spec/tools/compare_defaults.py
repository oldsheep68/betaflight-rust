#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Vergleicht zwei Ausgaben im Format "pgn hex" und nennt Feld und Offset jeder Abweichung.

Aufruf: compare_defaults.py <C> <Rust>
"""
import pathlib
import sys
import tomllib

PG = pathlib.Path(__file__).resolve().parents[1] / "contracts" / "pg"


def load(path):
    return {int(p): bytes.fromhex(h) for p, _, h in (l.rstrip("\n").partition(" ") for l in open(path))}


def fields(pgn):
    for f in PG.glob(f"{pgn:04}-*.toml"):
        t = tomllib.loads(f.read_text())
        return t["name"], t.get("fields", [])
    return "?", []


def main(c_path, rust_path):
    c, rust, count = load(c_path), load(rust_path), 0
    # Gruppen, die C bei diesem Board nicht einbaut, sind keine Abweichung.
    for pgn in sorted(c):
        a, b = c.get(pgn), rust.get(pgn)
        if a == b:
            continue
        name, members = fields(pgn)
        if b is None or len(a) != len(b):
            print(f"{pgn} {name}: Länge C {len(a)}, Rust {b and len(b)}")
            count += 1
            continue
        for i, (x, y) in enumerate(zip(a, b)):
            if x != y:
                hit = [m for m in members if isinstance(m.get("offset"), int) and m["offset"] <= i]
                field = max(hit, key=lambda m: m["offset"])["name"] if hit else ""
                print(f"{pgn} {name}[{i}] {field}: C {x:#04x} Rust {y:#04x}")
                count += 1
    print(f"{count} Abweichungen")
    return 1 if count else 0


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
