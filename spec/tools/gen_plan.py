#!/usr/bin/env python3
"""Zerlegt den C-Quelltext lückenlos in Portierungseinheiten von höchstens 400 Zeilen.

Aufruf: gen_plan.py <betaflight-wurzel> <plan-ordner>
Schreibt units.toml (alle Einheiten) und coverage.md (Übersicht).
Exitcode 1, wenn eine C-Datei keiner Regel entspricht.
"""
import collections
import re
import sys
from pathlib import Path

root, out = Path(sys.argv[1]), Path(sys.argv[2])
MAX = 400
# Regel: (Muster, Meilenstein, Ziel-Crate, Bemerkung). Erste passende gewinnt.
RULES = [
    (r"src/main/(common/|ctype\.h)", "M1", "bf-common", ""),
    (r"src/main/pg/", "M1", "bf-config", "Strukturen kommen aus contracts/pg"),
    (r"src/main/config/", "M1", "bf-config", ""),
    (r"src/main/build/", "M1", "bf-config", ""),
    (r"src/main/target/", "M1", "bf-config", "USE_-Schalter werden Cargo-Features"),
    (r"src/main/msp/", "M1", "bf-msp", ""),
    (r"src/main/cli/", "M1", "bf-cli", ""),
    (r"src/main/scheduler/", "M1", "bf-core", ""),
    (r"src/main/(main\.c|platform\.h)", "M1", "firmware", ""),
    (r"src/main/drivers/(accgyro|bus|exti|dma|dshot|motor|pwm_output|timer|system|time|io|resource|nvic|buf_writer|serial|usb)", "M2", "bf-drivers", ""),
    (r"src/main/sensors/(gyro|acc|initial|board|sensors|esc|battery|voltage|current|adc)", "M2", "bf-sensors", ""),
    (r"src/main/flight/(pid|mixer|imu|failsafe|rpm|dyn|kalman|feedforward|airmode)", "M2", "bf-flight", ""),
    (r"src/main/fc/", "M2", "bf-core", ""),
    (r"src/main/rx/", "M2", "bf-rx", ""),
    (r"src/main/flight/", "M3", "bf-flight", ""),
    (r"src/main/sensors/", "M3", "bf-sensors", ""),
    (r"src/main/drivers/", "M3", "bf-drivers", ""),
    (r"src/main/(io|osd|cms|telemetry|blackbox|msc)/", "M3", "bf-io", ""),
    (r"src/main/vcp", "M4", "firmware", ""),
    (r"src/platform/common/stm32/", "M4", "bf-hal-stm32", "von mehreren Familien genutzt; F405-Anteil zuerst"),
    (r"src/platform/STM32/", "M4", "bf-hal-stm32", "F405-Anteil zuerst"),
    (r"src/platform/AT32/", "M5", "bf-hal-at32", ""),
    (r"src/platform/PICO/", "M5", "bf-hal-rp2350", ""),
    (r"src/platform/(APM32|GD32|CH32|UM32|X32)/", "M6", "bf-hal-vendor", "Hersteller-SDK per FFI erlaubt"),
    (r"src/platform/ESP32/", "M7", "bf-hal-esp32", "ESP-IDF per FFI erlaubt"),
    (r"src/platform/SIMULATOR/", "M1", "bf-sitl", ""),
    (r"src/platform/common/", "M4", "bf-hal-stm32", ""),
]
SKIP = []


def chunks(lines):
    """Schnitt am Funktionsende, bei Riesenfunktionen vor einem 'case' oder einer Leerzeile."""
    start, n, res = 0, len(lines), []
    while start < n:
        if n - start <= MAX:
            res.append((start + 1, n))
            break
        lim = start + MAX
        cut = next((i + 1 for i in range(lim - 1, start + 60, -1) if lines[i].startswith("}")), None)
        if cut is None:
            cut = next((i for i in range(lim - 1, start + 60, -1) if re.match(r" {4}case ", lines[i])), None)
        if cut is None:
            cut = next((i for i in range(lim - 1, start + 60, -1) if not lines[i].strip()), lim)
        res.append((start + 1, cut))
        start = cut
    return res


tests = {p.stem.removesuffix("_unittest"): p.name for p in (root / "src/test/unit").glob("*_unittest.cc")}
units, skipped, bad, by = [], [], [], collections.Counter()
every = [f for d in ("src/main", "src/platform") for f in (root / d).rglob("*.[ch]")]
# Header mit gleichnamiger .c-Datei gehören zu deren Einheit, alle übrigen sind eigene Einheiten.
pair = {f.with_suffix(".c") for f in every if f.suffix == ".h"} & set(every)
for f in sorted(f for f in every if f.suffix == ".c" or f.with_suffix(".c") not in pair):
    rel = str(f.relative_to(root))
    if why := next((w for r, w in SKIP if re.search(r, rel)), None):
        skipped.append((rel, why))
        continue
    rule = next((r for r in RULES if re.match(r[0], rel)), None)
    if not rule:
        bad.append(rel)
        continue
    lines = f.read_text(errors="replace").splitlines()
    ch = chunks(lines)
    t = tests.get(f.stem) or next((v for k, v in tests.items() if k in (f"flight_{f.stem}", f"rx_{f.stem}", f"sensor_{f.stem}", f"telemetry_{f.stem}")), "")
    for i, (a, b) in enumerate(ch, 1):
        hdr = rel[:-1] + "h" if f in pair else ""
        units.append((rule[1], rule[2], rel, a, b, f"{i}/{len(ch)}", t, rule[3], hdr))
        by[rule[1]] += 1
units.sort(key=lambda u: u[0])
num = collections.Counter()
rows = []
for m, crate, rel, a, b, part, t, note, hdr in units:
    num[m] += 1
    rows.append(f'[[unit]]\nid = "U-{m}-{num[m]:04d}"\nmilestone = "{m}"\ncrate = "{crate}"\nsource = "{rel}"\n'
                f'lines = [{a}, {b}]\npart = "{part}"\n' + (f'c_test = "src/test/unit/{t}"\n' if t else "")
                + (f'header = "{hdr}"\n' if hdr else "") + (f'note = "{note}"\n' if note else ""))
out.mkdir(parents=True, exist_ok=True)
(out / "units.toml").write_text("# Automatisch erzeugt von tools/gen_plan.py. Nicht von Hand ändern.\n\n" + "\n".join(rows))
loc = collections.defaultdict(lambda: collections.Counter())
for m, crate, rel, a, b, *_ in units:
    loc[m][crate] += b - a + 1
md = ["# Abdeckung des C-Quelltexts", "", "Automatisch erzeugt von `tools/gen_plan.py`.", "",
      "| Meilenstein | Crate | Einheiten | Zeilen C |", "|---|---|---|---|"]
cnt = collections.Counter((u[0], u[1]) for u in units)
for m in sorted(loc):
    for c, n in sorted(loc[m].items()):
        md.append(f"| {m} | `{c}` | {cnt[m, c]} | {n} |")
md += ["", f"**Summe:** {len(units)} Einheiten, {sum(sum(v.values()) for v in loc.values())} Zeilen, "
       f"{len({u[2] for u in units})} Dateien.", "", "## Nicht portiert", ""]
md += [f"- `{r}`: {w}" for r, w in skipped] or ["Keine."]
(out / "coverage.md").write_text("\n".join(md) + "\n")
print(dict(by), len(units), "Einheiten,", len(skipped), "ausgelassen")
for b in bad:
    print("KEINE REGEL", b)
sys.exit(bool(bad))
