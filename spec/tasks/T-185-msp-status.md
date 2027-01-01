+++
id = "T-185"
title = "MSP: Nachrichten für den Verbindungsaufbau der App"
status = "done"
layer = "core"
depends = ["T-180"]
requirements = ["REQ-UPD-001"]
targets = []
paths = ["crates/bf-msp/src/status.rs", "crates/bf-msp/tests/status.rs"]
context = [
  "ref/betaflight/src/main/msp/msp.c:850-930",
  "ref/betaflight/src/main/msp/msp.c:990-1005",
  "ref/betaflight/src/main/msp/msp.c:1195-1285",
  "ref/betaflight/src/main/msp/msp.c:1901-1960",
  "ref/betaflight/src/main/msp/msp.c:2524-2535",
  "ref/betaflight/src/main/msp/msp.c:2770-2830",
  "ref/betaflight/src/main/msp/msp.c:4157-4180",
  "ref/betaflight/src/main/msp/msp.c:4488-4505",
  "ref/betaflight-app/src/js/serial_backend.ts:314-350",
  "ref/betaflight-app/src/js/serial_backend.ts:720-785",
]

[[test]]
id = "T-185-T1"
level = "host"
command = 'cargo test -p bf-msp --test status'
measure = 'Länge und Feldlage jeder Antwort gegen contracts/golden/sitl-msp.toml (bei gleicher Struktur), Werte des Ruhezustands gegen eine Tabelle im Test'
expect = 'alle unter Vorgaben genannten Nachrichten beantwortet, Längen gleich, ausser den dort begründeten Ausnahmen'
+++

# MSP: Nachrichten für den Verbindungsaufbau der App

## Ziel
Die App verbindet sich vollständig, obwohl Sensoren und Flugfunktionen in M1 noch fehlen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Status<'a> { pub cycle_time_us: u16, pub i2c_errors: u16, pub sensors: u16, pub load_percent: u16,
    pub arming_disable_flags: u32, pub reboot_required: bool, pub cpu_temp_c: i16, pub craft_name: &'a str, pub pilot_name: &'a str }
pub enum Action { None, SetArmingDisabled(bool) }
pub fn reply(cmd: u16, req: &mut Reader, st: &Status, cfg: &Config, w: &mut Writer) -> Option<(MspResult, Action)>;
```

## Vorgaben
- Lesen: MSP_STATUS, MSP_STATUS_EX, MSP_NAME, MSP2_GET_TEXT, MSP_FEATURE_CONFIG, MSP_ANALOG, MSP_BATTERY_STATE, MSP_BATTERY_CONFIG, MSP_BOXNAMES, MSP_BLACKBOX_CONFIG, MSP_DATAFLASH_SUMMARY, MSP_SDCARD_SUMMARY. Nummern aus `contracts/msp/messages.toml`.
- Schreiben: MSP_SET_ARMING_DISABLED (`msp.c:4157`) und MSP_SET_RTC (`msp.c:4488`): Argumente lesen, Ack.
- Nicht vorhandene Hardware ehrlich melden: 0 V, 0 Zellen, keine Sensoren, Dataflash und SD-Karte "nicht unterstützt". `arming_disable_flags` ist in M1 nie 0.
- Zeigen die Quelltextausschnitte ein Feld nicht vollständig, im Bericht melden.

## Nicht im Umfang
- echte Messwerte

## Fertig wenn
- Test bestanden
