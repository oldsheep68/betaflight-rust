#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Schreibt eine Intel-HEX-Datei per DFU in belegte Bereiche.

Nur die belegten Bereiche werden geschrieben, mit
`dfu-util -d 0483:df11 -p <path> -a 0 -s <adresse> -D <teil.bin>`;
der letzte Schreibaufruf schreibt die Vektortabelle. Danach wird
zurückgelesen und verglichen (mit `--mass-erase` der ganze Flash, sonst
die geschriebenen Bereiche), denn dfu-util meldet auch bei
schreibgeschützten Sektoren Erfolg. Erst bei Gleichheit startet
`:leave` das Programm.
Vor jedem Schreiben, Lesen und Verlassen wird das Board über
`dfu-util -l` geprüft: Es muss genau ein Gerät mit der Kennung
`0483:df11` geben, dessen `alt=0`-Name mit `@Internal Flash` beginnt
und dessen Speicherplan nach `/0x08000000/` exakt zum gewählten
Board passt. Der Bereich 0x08004000-0x08007FFF (FLASH_CONFIG, beim
STM32G474 bis 0x08005FFF) wird verweigert, ebenso wird abgebrochen, wenn
die Sicherung unter `spec/evidence/` fehlt (STM32F405, STM32G474, AT32F435G).
Der AT32F435G meldet sich als `2e3c:df11`.
Kein `probe-rs erase`, kein Aufheben des Leseschutzes.

Aufruf:
`python3 hil/dfu_flash.py [--board STM32F405|STM32F411|STM32G474|AT32F435G] <hex> [--dry-run] [--mass-erase] [--wait <s>]`
`python3 hil/dfu_flash.py [--board ...] --read <adresse>:<länge> <datei> [--wait <s>]`
`python3 hil/dfu_flash.py [--board ...] --leave [--wait <s>]`
`python3 hil/dfu_flash.py [--board ...] --restore <sicherung.bin> [--wait <s>]`

`--restore` spielt eine mit `--read` gelesene Sicherung des ganzen Flashs
zurück, als einziger Weg auch den Bereich FLASH_CONFIG.
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

FORBIDDEN_START = 0x08004000
FORBIDDEN_END = 0x08007FFF
FLASH_START = 0x08000000
DFU_ID = "0483:df11"
# Nur dieses Gerät ansprechen (`--serial`); leer: das einzige vorhandene.
DFU_SERIAL = None
# Board trennt sich beim Verlassen vor der letzten Antwort (siehe `leave`).
LEAVE_DROPS_USB = False

BOARDS = {
    "STM32F405": {
        "layout": "04*016Kg,01*064Kg,07*128Kg",
        "flash_end": 0x08100000,
        "backup_required": True,
    },
    "AT32F435G": {
        "dfu_id": "2e3c:df11",
        "leave_drops_usb": True,
        "layout": "512*002Kg",
        "flash_end": 0x08100000,
        "backup_required": True,
        "backup": "dakefpvf435/flash.bin",
    },
    # Gleicher Chip, eigene Sicherung
    "JHEF435": {
        "dfu_id": "2e3c:df11",
        "leave_drops_usb": True,
        "layout": "512*002Kg",
        "flash_end": 0x08100000,
        "backup_required": True,
        "backup": "jhef435/flash1.bin",
    },
    "STM32G474": {
        "layout": "256*02Kg",
        "flash_end": 0x08080000,
        "config_end": 0x08005FFF,
        "leave_drops_usb": True,
        "backup_required": True,
        "backup": "betafpvg473/flash.bin",
    },
    # Gleicher Chip, eigene Sicherung
    "AIR65": {
        "layout": "256*02Kg",
        "flash_end": 0x08080000,
        "config_end": 0x08005FFF,
        "leave_drops_usb": True,
        "backup_required": True,
        "backup": "air65/flash.bin",
    },
    "STM32F411": {
        "layout": "04*016Kg,01*064Kg,03*128Kg",
        "flash_end": 0x08080000,
        "backup_required": False,
    },
}


class Refused(Exception):
    """Das gefundene DFU-Gerät passt nicht zum gewünschten Board."""


def is_candidate(line: str) -> bool:
    """Zeile aus `dfu-util -l` zur gesuchten Kennung und, falls verlangt, Seriennummer."""
    return f"[{DFU_ID}]" in line and (
        DFU_SERIAL is None or f'serial="{DFU_SERIAL}"' in line)


def find_device(listing: str, layout: str) -> str:
    """Gibt den `path` des einzigen passenden DFU-Geräts zurück.

    Betrachtet nur Zeilen mit `[DFU_ID]`. Mehr als ein
    verschiedener `path` wird verweigert, auch wenn eines passt.
    Das eine Gerät muss bei `alt=0` einen Namen haben, der mit
    `@Internal Flash` beginnt; der Teil nach `/0x08000000/` muss
    genau mit `layout` übereinstimmen (Leerzeichen am Rand
    zählen nicht).
    """
    entries = []
    for line in listing.splitlines():
        if not is_candidate(line):
            continue
        path_match = re.search(r'path="([^"]*)"', line)
        alt_match = re.search(r'\balt=(\d+)', line)
        name_match = re.search(r'name="([^"]*)"', line)
        if not path_match or not alt_match or not name_match:
            raise Refused(f"unvollständige DFU-Zeile: {line}")
        entries.append((path_match.group(1), int(alt_match.group(1)),
                        name_match.group(1)))

    if not entries:
        raise Refused(f"kein DFU-Gerät mit [{DFU_ID}] gefunden")

    paths = []
    for path, _alt, _name in entries:
        if path not in paths:
            paths.append(path)
    if len(paths) > 1:
        raise Refused(f"mehrere verschiedene path-Werte: {', '.join(paths)}")

    path = paths[0]
    alt0 = [name for p, alt, name in entries if p == path and alt == 0]
    if not alt0:
        found_names = ", ".join(name for _p, _alt, name in entries)
        raise Refused(
            f"keine alt=0-Zeile für path={path!r} "
            f"(gefunden: {found_names})"
        )
    if len(alt0) > 1:
        raise Refused(
            f"mehrere alt=0-Zeilen für path={path!r}: "
            + ", ".join(repr(name) for name in alt0)
        )
    name = alt0[0].strip()
    if not name.startswith("@Internal Flash"):
        raise Refused(f"alt=0-Name beginnt nicht mit @Internal Flash: {name!r}")
    marker = "/0x08000000/"
    if marker not in name:
        raise Refused(f"kein {marker} in alt=0-Name: {name!r}")
    found = name.split(marker, 1)[1].strip()
    if found != layout:
        raise Refused(
            f"Speicherplan stimmt nicht: gefunden {found}, "
            f"erwartet {layout}"
        )
    return path


def parse_hex(path):
    """Liest ein Intel-HEX-Datensatz; gibt eine Liste von (Adresse, Bytes) zurück."""
    records = []
    base = 0
    with open(path, "r", encoding="ascii") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            if not line.startswith(":"):
                raise SystemExit(f"ungültige Hex-Zeile: {line}")
            hexpart = line[1:]
            if len(hexpart) < 10 or len(hexpart) % 2:
                raise SystemExit(f"ungültige Hex-Zeile: {line}")
            try:
                raw = bytes.fromhex(hexpart)
            except ValueError as exc:
                raise SystemExit(f"Hex-Zeile {line}: {exc}") from exc
            length = raw[0]
            addr = int.from_bytes(raw[1:3], "big")
            typ = raw[3]
            if len(raw) != 4 + length + 1:
                raise SystemExit(f"Hex-Zeile mit falscher Länge: {line}")
            if sum(raw) & 0xFF:
                raise SystemExit(f"Hex-Zeile mit falscher Prüfsumme: {line}")
            if typ == 0:
                records.append((base + addr, raw[4:4 + length]))
            elif typ == 1:
                break
            elif typ == 5:
                pass
            elif typ == 4:
                if length != 2:
                    raise SystemExit(f"erweiterte Adresse mit falscher Länge: {line}")
                base = int.from_bytes(raw[4:6], "big") << 16
            else:
                raise SystemExit(f"unbekannter Hex-Typ {typ}: {line}")
    return records


def merge_ranges(records):
    """Fasst benachbarte Datensätze zu belegten Bereichen zusammen."""
    ranges = []
    for addr, data in records:
        if not data:
            continue
        end = addr + len(data)
        if ranges and addr <= ranges[-1][1]:
            if end > ranges[-1][1]:
                ranges[-1] = (ranges[-1][0], end)
            continue
        ranges.append((addr, end))
    return ranges


def sector_of(layout, addr):
    """Anfang des Flash-Sektors, in dem `addr` liegt (Plan wie `04*016Kg,...`)."""
    start = FLASH_START
    for count, size in re.findall(r"(\d+)\*(\d+)K", layout):
        for _ in range(int(count)):
            end = start + int(size) * 1024
            if addr < end:
                return start
            start = end
    raise SystemExit(f"Adresse 0x{addr:08X} ausserhalb des Speicherplans")


def join_same_sector(blocks, layout):
    """Verbindet Blöcke, die sich einen Sektor teilen; Lücken werden 0xFF.

    dfu-util löscht je Aufruf alle berührten Sektoren. Getrennt geschrieben,
    würde der zweite Block den ersten wieder löschen.
    """
    joined = []
    for start, data in sorted(blocks):
        if joined:
            prev, old = joined[-1]
            end = prev + len(old)
            if sector_of(layout, end - 1) == sector_of(layout, start):
                joined[-1] = (prev, old + b"\xff" * (start - end) + data)
                continue
        joined.append((start, data))
    return joined


def find_device_with_wait(layout, wait):
    """Sucht bis zu `wait` Sekunden (alle 0,5 s), solange kein Gerät da ist.

    Gibt `(status, path)` zurück: `("ok", path)`, `("refused", None)`,
    `("not_found", None)` oder `("error", None)`. Ein falsches oder
    zweites Gerät führt sofort zur Verweigerung.
    """
    deadline = time.monotonic() + max(wait, 0.0)
    while True:
        if shutil.which("dfu-util") is None:
            print("dfu-util nicht gefunden", file=sys.stderr)
            return ("error", None)
        try:
            result = subprocess.run(
                ["dfu-util", "-l"], capture_output=True, text=True
            )
        except OSError as exc:
            print(f"dfu-util -l fehlgeschlagen: {exc}", file=sys.stderr)
            return ("error", None)
        if result.returncode != 0:
            print(f"dfu-util -l fehlgeschlagen (Status {result.returncode})",
                  file=sys.stderr)
            return ("error", None)
        listing = result.stdout
        if not any(is_candidate(line) for line in listing.splitlines()):
            if time.monotonic() >= deadline:
                return ("not_found", None)
            remaining = deadline - time.monotonic()
            if remaining > 0:
                time.sleep(min(0.5, remaining))
            continue
        try:
            return ("ok", find_device(listing, layout))
        except Refused as exc:
            print(f"verweigert: {exc}", file=sys.stderr)
            return ("refused", None)


def run_dfu_util(path, extra_args, label):
    """Führt einen dfu-util-Aufruf mit `-d`, `-p` und `-a 0` aus."""
    cmd = ["dfu-util", "-d", DFU_ID, "-p", path, "-a", "0"] + extra_args
    print(f"{label}: {' '.join(cmd)}")
    result = subprocess.run(cmd)
    if result.returncode != 0:
        print(f"dfu-util fehlgeschlagen (Status {result.returncode})",
              file=sys.stderr)
        return 1
    return 0


def verify(path, blocks, flash_end, whole, tmp):
    """Liest zurück und vergleicht; 0 bei Gleichheit, sonst 1.

    `whole`: ganzen Flash vergleichen, ausserhalb der Blöcke muss er
    leer (0xFF) sein.
    """
    if whole:
        image = bytearray(b"\xff" * (flash_end - FLASH_START))
        for start, data in blocks:
            image[start - FLASH_START:start - FLASH_START + len(data)] = data
        blocks = [(FLASH_START, bytes(image))]
    for index, (start, data) in enumerate(blocks):
        dest = os.path.join(tmp, f"verify{index}.bin")
        if run_dfu_util(path, ["-s", f"0x{start:08X}:{len(data)}", "-U", dest],
                        "vergleiche") != 0:
            return 1
        try:
            with open(dest, "rb") as fh:
                got = fh.read()
        except OSError as exc:
            print(f"Rücklesen fehlgeschlagen: {exc}", file=sys.stderr)
            return 1
        if len(got) != len(data):
            print(f"Rücklesen unvollständig: {len(got)} statt {len(data)} "
                  "Bytes", file=sys.stderr)
            return 1
        wrong = [i for i in range(len(data)) if got[i] != data[i]]
        if wrong:
            print(f"Vergleich fehlgeschlagen: {len(wrong)} Bytes falsch, "
                  f"0x{start + wrong[0]:08X}-0x{start + wrong[-1]:08X}. "
                  "Programm nicht gestartet. Mögliche Ursache: "
                  "schreibgeschützte Sektoren.", file=sys.stderr)
            return 1
    print("Vergleich ok")
    return 0


def leave(path, tmp):
    """Verlässt den Bootloader und startet das Programm.

    AT32F435 und STM32G474 trennen sich, bevor sie die letzte Statusabfrage
    beantworten, dfu-util meldet dann Status 74. Gestartet haben sie, wenn
    der Bootloader weg ist.
    """
    status = run_dfu_util(
        path, ["-s", "0x08000000:4:leave", "-U",
               os.path.join(tmp, "leave.bin")], "starte")
    if status != 0 and LEAVE_DROPS_USB:
        time.sleep(1.0)
        listing = subprocess.run(["dfu-util", "-l"], capture_output=True,
                                 text=True)
        if listing.returncode == 0 and not any(
                is_candidate(line) for line in listing.stdout.splitlines()):
            print("Bootloader verlassen")
            return 0
    return status


def _status_to_exit(status):
    if status == "not_found":
        return 3
    return 1


def main():
    global DFU_ID, DFU_SERIAL, LEAVE_DROPS_USB
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("hex", nargs="?", help="Intel-HEX-Datei")
    parser.add_argument("--board", default="STM32F405",
                        choices=list(BOARDS),
                        help="Board (Standard: STM32F405)")
    parser.add_argument("--dry-run", action="store_true",
                        help="nur die geplanten Bereiche zeigen")
    parser.add_argument("--mass-erase", action="store_true",
                        help="ersten Schreibaufruf mit mass-erase:force")
    parser.add_argument("--wait", type=float, default=0.0,
                        help="bis zu dieser Zeit (s) neu suchen")
    parser.add_argument("--read", metavar="ADDR:LEN", default=None,
                        help="Adresse:Länge zum Lesen")
    parser.add_argument("--leave", action="store_true",
                        help="4 Byte lesen mit :leave")
    parser.add_argument("--restore", metavar="BIN", default=None,
                        help="Sicherung des ganzen Flashs zurückspielen")
    parser.add_argument("--serial", default=None,
                        help="nur das DFU-Gerät mit dieser Seriennummer ansprechen")
    args = parser.parse_args()

    board = BOARDS[args.board]
    DFU_ID = board.get("dfu_id", DFU_ID)
    DFU_SERIAL = args.serial
    LEAVE_DROPS_USB = board.get("leave_drops_usb", False)
    layout = board["layout"]
    flash_end = board["flash_end"]
    config_end = board.get("config_end", FORBIDDEN_END)
    backup_required = board["backup_required"]

    if args.read and args.leave:
        print("verweigert: --read und --leave zugleich", file=sys.stderr)
        return 1
    if args.dry_run and (args.read or args.leave):
        print("verweigert: --dry-run nur mit <hex>", file=sys.stderr)
        return 1
    if args.mass_erase and (args.read or args.leave):
        print("verweigert: --mass-erase nur beim Schreiben", file=sys.stderr)
        return 1
    if args.mass_erase and backup_required:
        print(f"verweigert: --mass-erase bei {args.board} "
              "(Sicherung nötig)", file=sys.stderr)
        return 1

    # --- Lesen -----------------------------------------------------
    if args.read:
        if not args.hex:
            print("verweigert: --read braucht eine Zieldatei",
                  file=sys.stderr)
            return 1
        dest = args.hex
        parts = args.read.split(":")
        if len(parts) != 2:
            print(f"verweigert: --read erwartet <adresse>:<länge>: "
                  f"{args.read}", file=sys.stderr)
            return 1
        try:
            addr = int(parts[0], 0)
            length = int(parts[1], 0)
        except ValueError:
            print(f"verweigert: ungültiges --read: {args.read}",
                  file=sys.stderr)
            return 1
        if length <= 0 or addr < FLASH_START or addr + length > flash_end:
            print(f"verweigert: --read 0x{addr:08X}:{length} "
                  f"liegt nicht in 0x{FLASH_START:08X}-0x{flash_end:08X}",
                  file=sys.stderr)
            return 1
        if os.path.exists(dest):
            print(f"verweigert: {dest} existiert bereits", file=sys.stderr)
            return 1
        status, path = find_device_with_wait(layout, args.wait)
        if status != "ok":
            return _status_to_exit(status)
        return run_dfu_util(
            path, ["-s", f"0x{addr:08X}:{length}", "-U", dest], "lese")

    # --- Zurückspielen ---------------------------------------------
    if args.restore:
        if args.hex or args.read or args.leave or args.dry_run or args.mass_erase:
            print("verweigert: --restore nur mit --board und --wait",
                  file=sys.stderr)
            return 1
        try:
            with open(args.restore, "rb") as fh:
                image = fh.read()
        except OSError as exc:
            print(f"verweigert: {exc}", file=sys.stderr)
            return 1
        if len(image) != flash_end - FLASH_START:
            print(f"verweigert: Sicherung hat {len(image)} Bytes, erwartet "
                  f"{flash_end - FLASH_START}", file=sys.stderr)
            return 1
        reset = int.from_bytes(image[4:8], "little")
        if not FLASH_START <= reset < flash_end:
            print(f"verweigert: Startadresse 0x{reset:08X} liegt nicht im "
                  "Flash, das ist keine Firmware", file=sys.stderr)
            return 1
        status, path = find_device_with_wait(layout, args.wait)
        if status != "ok":
            return _status_to_exit(status)
        with tempfile.TemporaryDirectory() as tmp:
            if run_dfu_util(path, ["-s", f"0x{FLASH_START:08X}", "-D",
                                   args.restore], "schreibe") != 0:
                return 1
            if verify(path, [(FLASH_START, image)], flash_end, False, tmp) != 0:
                return 1
            return leave(path, tmp)

    # --- Verlassen -------------------------------------------------
    if args.leave:
        if args.hex:
            print("verweigert: --leave ohne Dateiangabe", file=sys.stderr)
            return 1
        status, path = find_device_with_wait(layout, args.wait)
        if status != "ok":
            return _status_to_exit(status)
        with tempfile.TemporaryDirectory() as tmp:
            return leave(path, tmp)

    # --- Schreiben -------------------------------------------------
    if not args.hex:
        print("verweigert: keine Hex-Datei angegeben", file=sys.stderr)
        return 1

    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    flash1 = os.path.join(root, "spec", "evidence",
                          board.get("backup", "T-005/flash1.bin"))
    if not args.dry_run and backup_required and not os.path.isfile(flash1):
        print(f"verweigert: {flash1} fehlt", file=sys.stderr)
        return 1

    records = parse_hex(args.hex)
    ranges = merge_ranges(records)
    for start, end in ranges:
        if start < FLASH_START or end > flash_end:
            print(
                f"verweigert: Bereich 0x{start:08X}-0x{end - 1:08X} "
                f"liegt nicht in 0x{FLASH_START:08X}-0x{flash_end:08X}",
                file=sys.stderr,
            )
            return 1
        if start <= config_end and end - 1 >= FORBIDDEN_START:
            print(
                f"verweigert: Bereich 0x{start:08X}-0x{end - 1:08X} "
                f"berührt 0x{FORBIDDEN_START:08X}-0x{config_end:08X}",
                file=sys.stderr,
            )
            return 1

    # Bereiche als zusammenhängende Datenblöcke zusammensetzen.
    blocks = []
    for start, end in ranges:
        data = bytearray()
        for addr, chunk in records:
            if start <= addr < end:
                data.extend(chunk)
        blocks.append((start, bytes(data)))
    blocks = join_same_sector(blocks, layout)
    # Vektortabelle zuletzt: Bricht das Schreiben ab, startet kein halbes Programm.
    blocks.sort(reverse=True)

    if args.dry_run:
        for start, data in blocks:
            print(f"geplant: 0x{start:08X} ({len(data)} Bytes)")
        return 0

    status, path = find_device_with_wait(layout, args.wait)
    if status != "ok":
        return _status_to_exit(status)

    with tempfile.TemporaryDirectory() as tmp:
        for index, (start, data) in enumerate(blocks):
            part = os.path.join(tmp, f"part{index}.bin")
            with open(part, "wb") as fh:
                fh.write(data)
            suffix = ""
            if index == 0 and args.mass_erase:
                suffix += ":mass-erase:force"
            rc = run_dfu_util(
                path, ["-s", f"0x{start:08X}{suffix}", "-D", part],
                "schreibe")
            if rc != 0:
                return 1
        if verify(path, blocks, flash_end, args.mass_erase, tmp) != 0:
            return 1
        return leave(path, tmp)


if __name__ == "__main__":
    sys.exit(main())
