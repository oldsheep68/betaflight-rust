#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Nennt Konfigurationsgruppen, die der Port speichert, aber in der F405-Firmware nicht auswertet.

Aufruf im Wurzelordner. Speichern, Prüfen und Übertragen (bf-config, bf-msp, bf-cli) zählt nicht als Auswertung. Gesucht
wird der Typname oder die PGN in einer Konstante oder in `find(…)`. Grenzen: Eine gefundene Gruppe kann unbenutzte
Felder haben, und der gefundene Code muss nicht aus der Hauptschleife erreichbar sein.
"""
import pathlib
import re
import tomllib

CRATES = ("bf-core", "bf-drivers", "bf-flight", "bf-fw-stm32", "bf-io", "bf-rx", "bf-sensors")

code = ""
for crate in CRATES:
    for path in pathlib.Path("crates", crate, "src").rglob("*.rs"):
        code += re.sub(r"(?m)//.*$", "", path.read_text())
numbers = {int(n) for n in re.findall(r"(?:PGN?_?\w*\s*:\s*\w+\s*=\s*|find\()(\d+)", code)}
for path in sorted(pathlib.Path("spec/contracts/pg").glob("[0-9]*.toml")):
    group = tomllib.loads(path.read_text())
    names = {group["name"], group.get("c_type", "").removesuffix("_t")} - {""}
    types = "|".join(re.escape(n[0].upper() + n[1:]) for n in names)
    if group["pgn"] not in numbers and not re.search(rf"\b({types})\b", code):
        print(group["pgn"], group["name"])
