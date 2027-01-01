#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Baut das C-Original fuer die Black Pill. Ergebnis: dist/c_BLACKPILLF411.hex (25 MHz) und dist/c_BLACKPILLF411H8.hex (8 MHz).
# Flasht nichts. Benutzt den vorhandenen arm-none-eabi-gcc statt der vom Original verlangten Version.
set -eu
ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
mkdir -p "$ROOT/dist"
for c in BLACKPILLF411 BLACKPILLF411H8; do
    make -C "$ROOT/ref/betaflight" CONFIG="$c" CONFIG_DIR="$ROOT/spec/boards" \
        GCC_REQUIRED_VERSION="$(arm-none-eabi-gcc -dumpversion)" -j4 hex >"$ROOT/dist/c_$c.log" 2>&1 ||
        { tail -20 "$ROOT/dist/c_$c.log" >&2; exit 1; }
    cp "$ROOT/ref/betaflight/obj/betaflight_2026.12.2_STM32F411_$c.hex" "$ROOT/dist/c_$c.hex"
    echo "erzeugt: dist/c_$c.hex"
done
