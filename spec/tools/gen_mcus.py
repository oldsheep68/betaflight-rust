#!/usr/bin/env python3
"""Erzeugt plan/mcus.toml und plan/boards.csv.
Aufruf: gen_mcus.py <ref-ordner> <plan-ordner>
Eingaben in <ref>: targets_raw.txt, targets_ld.txt (aus 'make -pn'), betaflight/, betaflight/src/config
"""
import collections, csv, json, re, sys
from pathlib import Path

ref, out = Path(sys.argv[1]), Path(sys.argv[2])
bf = ref / "betaflight"
ld2 = {}
for l in (ref / "targets_ld.txt").read_text().splitlines():
    t, r = l.split("|", 1)
    if m := re.search(r"([\w.]+\.ld)", r):
        ld2[t] = m[1]
boards, rows = collections.Counter(), []
for c in sorted((bf / "src/config/configs").rglob("config.h")):
    s = c.read_text(errors="replace")
    g = lambda k: (re.search(rf"^\s*#\s*define\s+{k}\s+(\S+)", s, re.M) or [None, ""])[1].strip('"')
    mcu = g("FC_TARGET_MCU")
    boards[mcu] += 1
    rows.append([g("BOARD_NAME") or c.parent.name, mcu, g("MANUFACTURER_ID"), " ".join(sorted(set(re.findall(r"^\s*#\s*define\s+USE_(?:ACCGYRO|GYRO_SPI)_(\w+)", s, re.M)))), str(c.relative_to(bf))])
with open(out / "boards.csv", "w", newline="") as f:
    w = csv.writer(f)
    w.writerow(["board", "mcu", "manufacturer", "gyros", "source"])
    w.writerows(rows)
FAM = {"STM32": ("M4", "rust"), "AT32": ("M5", "rust"), "PICO": ("M5", "rust"), "ESP32": ("M7", "ffi")}
UNREL = {"STM32C591", "ESP32C5", "ESP32P4", "ESP32S3", "ESP32WROOM"}
txt = ["# Automatisch erzeugt von tools/gen_mcus.py aus den Makefiles und Linkerskripten des Originals.\n"
       "# regions: Speicherbereiche wörtlich aus dem Linkerskript. Diese Aufteilung ist einzuhalten.\n"]
n = 0
for l in sorted((ref / "targets_raw.txt").read_text().splitlines()):
    t, fam, r = l.split("|", 2)
    if fam == "SIMULATOR" or not r:
        continue
    n += 1
    kv = dict(re.split(r" *:?= *", x, maxsplit=1) for x in r.strip(";").split(";") if "=" in x)
    a = kv.get("ARCH_FLAGS", "")
    tri = ("thumbv7em-none-eabihf" if re.search("cortex-m[47]", a) else "thumbv8m.main-none-eabihf" if re.search("cortex-m(33|55)", a)
           else "riscv32imafc-unknown-none-elf" if "rv32imafc" in a else "riscv32imac-unknown-none-elf" if "rv32imac" in a
           else {"ESP32S3": "xtensa-esp32s3-none-elf"}.get(t, "xtensa-esp32-none-elf"))
    ld = ld2.get(t) or re.search(r"([\w.]+\.ld)", kv.get("LD_SCRIPT", ""))[1]
    hit = list((bf / "src/platform").rglob(ld))
    reg = []
    if hit:
        body = re.sub(r"/\*.*?\*/", "", hit[0].read_text(errors="replace"), flags=re.S)
        if m := re.search(r"MEMORY\s*\{(.*?)\}", body, re.S):
            reg = [re.sub(r"\s+", " ", x).strip() for x in m[1].splitlines() if "ORIGIN" in x]
    ms, strat = FAM.get(fam, ("M6", "ffi"))
    if t == "STM32F405":
        ms = "M1"
    txt.append(f'\n[[mcu]]\nid = "{t}"\nfamily = "{fam}"\nmilestone = "{ms}"\nsdk = "{strat}"\nreleased = {str(t not in UNREL).lower()}\n'
               f'boards = {boards[t]}\ntarget_mcu = "{kv.get("TARGET_MCU", "")}"\nflash_kib = "{kv.get("MCU_FLASH_SIZE", "")}"\nrust_target = "{tri}"\n'
               f'output = "{kv.get("DEFAULT_OUTPUT", "hex")}"\nlinker_script = "{hit[0].relative_to(bf) if hit else ld + " (wird beim C-Build erzeugt)"}"\nregions = {json.dumps(reg, ensure_ascii=False)}\n')
(out / "mcus.toml").write_text("".join(txt))
print(n, "MCUs,", len(rows), "Boards,", "ohne Speicherbereiche:", txt.__str__().count("regions = []"))
