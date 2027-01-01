#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Baut die C-Firmware je Board und legt deren Vorgaben als <ziel>/<BOARD>.txt ab. Vorhandene Ergebnisse bleiben.
# Aufruf: c_defaults_boards.sh <python mit unicorn> <ziel> <BOARD>...   (im Wurzelordner; JOBS=4 je Bau)
py=$1 out=$2; shift 2
for b in "$@"; do
    [ -s "$out/$b.txt" ] && continue
    mcu=$(sed -n 's/^#define  *FC_TARGET_MCU  *\([A-Z0-9]*\).*/\1/p' ref/betaflight/src/config/configs/*/"$b"/config.h)
    obj=ref/betaflight/obj
    elf=$obj/main/betaflight_${mcu}_$b.elf
    if make -C ref/betaflight -j"${JOBS:-4}" CONFIG="$b" GCC_REQUIRED_VERSION=13.2.1 > "$out/$b.log" 2>&1 \
        && "$py" spec/tools/c_defaults.py "$elf" > "$out/$b.tmp" 2>> "$out/$b.log"; then
        mv "$out/$b.tmp" "$out/$b.txt"; rm -f "$out/$b.log"
    else
        rm -f "$out/$b.tmp"; echo "FEHLER $b: $(grep -iE 'error|overflow' "$out/$b.log" | head -1)"
    fi
    # nur die Dateien dieses Baus
    rm -rf "$obj/main/${mcu}_$b" "$obj/main/betaflight_${mcu}_$b".* "$obj"/betaflight_*_"${mcu}_$b".hex
done
