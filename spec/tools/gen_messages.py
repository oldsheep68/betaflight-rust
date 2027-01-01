#!/usr/bin/env python3
"""Erzeugt contracts/msp/messages.toml aus den MSP-Headern des C-Originals.

Aufruf: gen_messages.py <betaflight-wurzel> <ausgabe.toml>
probe = true nur bei Lesebefehlen ohne Nebenwirkung und ohne Pflichtargument.
"""
import json
import re
import sys
from pathlib import Path

root, out = Path(sys.argv[1]), Path(sys.argv[2])
src = {p: p.read_text(errors="replace") for p in (root / "src/main").rglob("*.c")}
# nie blind senden: Schreiben, Neustart, Kalibrierung, Löschen, Passthrough
UNSAFE = re.compile(r"SET|REBOOT|RESET|CALIBRATION|EEPROM|ERASE|PASSTHROUGH|DEBUG_?MSG|BIND|SELECT|COPY|ARMING_DISABLE"
                    r"|SEND|DATAFLASH_READ|MULTIPLE|V2_FRAME|WRITE|DISPLAYPORT|CLI_|GET_TEXT|SIMPLIFIED|VTXTABLE|MOTOR_OUTPUT_REORDERING$"
                    r"|TX_INFO|RESERVE|BEACON|RAW_GPS|DISTANCE|LED_STRIP_CONFIG_VALUES|SENSOR_[A-Z]+$|WP")
rows, seen = [], set()
for h in ["msp_protocol.h", "msp_protocol_v2_common.h", "msp_protocol_v2_betaflight.h"]:
    for m in re.finditer(r"^#define\s+(MSP2?_[A-Z0-9_]+)\s+(0x[0-9A-Fa-f]+|\d+)\b[ \t]*(?://+[ \t!<]*(.*))?$",
                         (root / "src/main/msp" / h).read_text(), re.M):
        nm, val, doc = m[1], int(m[2], 0), (m[3] or "").strip()
        if nm in ("MSP_PROTOCOL_VERSION",) or "FLAG" in nm or nm in seen:
            continue
        seen.add(nm)
        where = []
        for p, t in src.items():
            for x in re.finditer(rf"\bcase\s+{nm}\s*:", t):
                where.append(f"{p.relative_to(root)}:{t.count(chr(10), 0, x.start()) + 1}")
        probe = bool(where) and not UNSAFE.search(nm)
        rows.append((val, nm, doc, where, probe))
rows.sort()
out.parent.mkdir(parents=True, exist_ok=True)
out.write_text("# Automatisch erzeugt aus src/main/msp/msp_protocol*.h.\n"
               "# handler = Fundstelle im C-Code; leer = im Original nicht implementiert.\n" + "".join(
    f"\n[[msg]]\nid = {v}\nname = {json.dumps(n)}\ndoc = {json.dumps(d)}\nhandler = {json.dumps(w)}\nprobe = {str(p).lower()}\n"
    for v, n, d, w, p in rows))
print(len(rows), "Nachrichten,", sum(1 for r in rows if r[3]), "implementiert,", sum(r[4] for r in rows), "als Leseprobe")
