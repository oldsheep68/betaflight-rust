+++
id = "T-180"
title = "MSP: Kennung der Firmware"
status = "done"
layer = "core"
depends = ["T-110", "T-140"]
requirements = ["REQ-MSP-002"]
targets = []
paths = ["crates/bf-msp/src/ident.rs", "crates/bf-msp/tests/ident.rs", "crates/bf-config/src/version.rs"]
context = [
  "ref/betaflight/src/main/msp/msp.c:706-848",
  "ref/betaflight/src/main/msp/msp.c:864-869",
  "ref/betaflight/src/main/build/version.h:28-78",
  "ref/betaflight/src/main/msp/msp_build_info.c:200-217",
  "spec/contracts/golden/sitl-msp.toml:1-32",
]

[[test]]
id = "T-180-T1"
level = "host"
command = 'cargo test -p bf-msp --test ident'
measure = 'Antworten auf 1, 2, 3, 4 gegen contracts/golden/sitl-msp.toml mit den BoardInfo-Werten des SITL'
expect = 'bytegleich; ID 5 hat 26 Byte plus 2 je Build-Option'
verifies = ["REQ-MSP-002"]
+++

# MSP: Kennung der Firmware

## Ziel
Die Betaflight App erkennt die Rust-Firmware als Betaflight 2026.12.2 auf dem richtigen Board.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct BoardInfo<'a> {
    pub board_identifier: [u8; 4], pub hardware_revision: u16, pub has_max7456: bool,
    pub capabilities: u8, pub target_name: &'a str, pub board_name: &'a str, pub manufacturer_id: &'a str,
    pub signature: [u8; 32], pub mcu_type_name: &'a str, pub configuration_state: u8,
    pub gyro_rate_hz: u16, pub problems: u32, pub spi_devices: u8, pub i2c_devices: u8,
    pub build_date: &'a [u8; 11], pub build_time: &'a [u8; 8], pub git_revision: &'a [u8; 7],
    pub build_options: &'a [u16], pub uid: [u32; 3],
}
/// true, wenn cmd zu diesem Modul gehört und beantwortet wurde.
pub fn reply(cmd: u16, info: &BoardInfo, w: &mut Writer) -> bool;
```

## Vorgaben
- Beantwortet: 1 API_VERSION, 2 FC_VARIANT, 3 FC_VERSION, 4 BOARD_INFO, 5 BUILD_INFO, 160 UID, 0x300C MCU_INFO. IDs mit `contracts/msp/messages.toml` abgleichen.
- Version 2026.12.2, API 1.49, Protokoll 0, Kennung `BTFL` als Konstanten in `bf-config/src/version.rs`.
- Nur wahre Fähigkeiten melden: Build-Optionen für nicht vorhandene Funktionen bleiben leer.
- Signaturlänge am C-Quelltext prüfen (`SIGNATURE_LENGTH`).

## Nicht im Umfang
- Kürzere Antwort an VTX-Ports (M3)

## Fertig wenn
- Test bestanden
