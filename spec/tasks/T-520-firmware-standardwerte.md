+++
id = "T-520"
title = "Firmware startet mit Boardvorgaben"
status = "done"
layer = "system"
depends = ["T-512", "T-515"]
requirements = ["REQ-CFG-004", "REQ-CFG-005", "REQ-MEM-002"]
targets = []
paths = ["crates/bf-fw-stm32/src/config.rs", "crates/bf-fw-stm32/src/board.rs", "crates/bf-fw-stm32/tests/fw_stm32.rs", "firmware/f405/src/board.rs", "firmware/f411/src/board.rs"]
context = [
  "crates/bf-fw-stm32/src/config.rs",
  "crates/bf-fw-stm32/src/board.rs",
  "crates/bf-fw-stm32/tests/fw_stm32.rs",
  "firmware/f405/src/board.rs",
  "firmware/f411/src/board.rs",
]

[[test]]
id = "T-520-T1"
level = "host"
command = 'cargo test -p bf-fw-stm32'
measure = 'Laden aus leerem, beschädigtem und unvollständigem Abbild'
expect = 'alle bestanden'
verifies = ["REQ-CFG-005", "REQ-CFG-004"]

[[test]]
id = "T-520-T2"
level = "host"
command = 'cargo xtask build --board STM32F405 --report-size && cargo xtask check-layout --board STM32F405 && cargo xtask build --board STM32F411 --report-size && cargo xtask check-layout --board STM32F411'
measure = 'beide Firmwares, höchstens 204800 Byte Flash und 65536 Byte RAM'
expect = 'Exitcode 0'
verifies = ["REQ-MEM-002"]
+++

# Firmware startet mit Boardvorgaben

## Ziel
Nach vollständigem Löschen startet die Firmware mit denselben Werten wie das C-Original, und `save` schreibt ein vollständiges Abbild. Fehlt dem C-Original ein Datensatz, setzt es alles zurück; das passiert danach nicht mehr.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
`BoardDef` bekommt `pub defaults: &'static BoardDefaults`. `load_config(image, def)` behält seine Signatur.

## Vorgaben
- `load_config`: immer mit `Config::with_board(def.defaults)` beginnen, dann `eeprom::load`. Bei Fehler wieder `Config::with_board`. Das Setzen von Kennung und Quarz in Gruppe 18 entfällt, das steht jetzt in der Boardtabelle.
- **Bewusste Abweichung vom C-Original** (`fc/init.c:422` setzt bei einer fehlenden Gruppe alles zurück): Fehlende Gruppen bekommen Boardvorgaben, vorhandene bleiben. So steht es in `spec/architecture.md`, D-13. Als Kommentar an die Funktion.
- JHEF405PRO: `bf_config::boards::jhef405pro::JHEF405PRO`.
- Black Pill: von Hand eine kleine `static BoardDefaults` in `firmware/f411/src/board.rs` mit zwei Patches für Gruppe 18: Offset 7 = Kennung, Offset 13 = Quarz in MHz (bisherige Werte aus `BoardDef`).
- Vorhandene Tests, die `Unported`-Gruppen nach leerem Abbild erwarten, an das neue Verhalten anpassen und im Bericht nennen.
- Tests: leeres Abbild (nur 0xFF) → keine Gruppe `Unported`, Kennung und Quarz richtig, nicht `is_dirty`; Abbild mit fehlender Gruppe → Rest behalten; beschädigte CRC → Boardvorgaben; geänderter Wert überlebt Speichern und Laden.

## Nicht im Umfang
- Hardwaretest (T-525)
- SITL: vergleicht gegen das C-SITL mit dessen eigenen Vorgaben und bleibt bei `Config::new()`

## Fertig wenn
- Alle Tests bestanden
