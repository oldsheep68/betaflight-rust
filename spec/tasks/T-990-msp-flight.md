+++
id = "T-990"
title = "MSP: Fluglage, Knüppel, Motoren, Akku für die App"
status = "done"
layer = "app"
depends = ["T-970", "T-762"]
requirements = ["REQ-MSP-011"]
targets = []
paths = ["crates/bf-msp/src/flight.rs", "crates/bf-msp/src/lib.rs", "crates/bf-msp/Cargo.toml", "crates/bf-msp/tests/flight.rs", "crates/bf-core/src/port.rs", "crates/bf-core/src/app.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-msp/src/status.rs:105-150",
  "crates/bf-msp/src/status.rs:564-600",
  "crates/bf-core/src/port.rs:340-360",
  "crates/bf-core/src/app.rs:100-150",
  "crates/bf-common/src/sbuf.rs:1-60",
  "crates/bf-flight/src/shared.rs:195-300",
  "ref/betaflight/src/main/msp/msp.c:850-858",
  "ref/betaflight/src/main/msp/msp.c:882-899",
  "ref/betaflight/src/main/msp/msp.c:1250-1275",
  "ref/betaflight/src/main/msp/msp.c:1303-1318",
  "ref/betaflight/src/main/msp/msp.c:1422-1434",
  "ref/betaflight/src/main/msp/msp_box.c:428-444",
]

[[test]]
id = "T-990-1"
level = "host"
command = 'cargo test -p bf-msp --test flight'
measure = 'sechs Nachrichten und Flugzustandsbits bei 300 Zuständen gegen C'
expect = 'bytegleich'
verifies = ["REQ-MSP-011"]

[[test]]
id = "T-990-2"
level = "host"
command = 'cargo test -p bf-core'
measure = 'alle Tests von bf-core'
expect = 'bestanden'
verifies = ["REQ-MSP-011"]
+++

# MSP: Fluglage, Knüppel, Motoren, Akku für die App

## Ziel
Die App zeigt Lage, Knüppel, Motoren und Akku des Ports.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Momentaufnahme, vom Aufrufer gefüllt
#[derive(Clone, Debug, Default)]
pub struct FlightView {
    pub attitude: [i16; 3], pub rc_us: [u16; 18], pub channels: u8, pub motors: [u16; 8], pub acc: [f32; 3], pub gyro_dps: [i16; 3],
    pub cells: u8, pub vbat: u16, pub amperage: i32, pub mah: i32, pub rssi: u16, pub battery_state: u8,
    pub flight_modes: u16, pub boxes: u64, pub armed: bool, pub arming_disable: u32,
}
/// `false`: Nachricht gehört nicht hierher
pub fn reply(cmd: u16, v: &FlightView, cfg: &Config, w: &mut Writer) -> bool;
/// `packFlightModeFlags`: Bits in der Reihenfolge von MSP_BOXIDS
pub fn pack_modes(v: &FlightView, active_ids: &[u8]) -> u64;
```

## Vorgaben
- Nachrichten: MSP_RAW_IMU 102, MSP_MOTOR 104, MSP_RC 105, MSP_ATTITUDE 108, MSP_ANALOG 110, MSP_BATTERY_STATE 130.
- Gier in ganzen Grad (`/ 10`), Roll und Nick in 0,1°. Magnetwerte 0. `lrintf` rundet zur geraden Zahl.
- `getLegacyBatteryVoltage` ist `(vbat + 5) / 10`.
- In `port.rs` fragt `dispatch` zuerst `ident`, dann `flight::reply`, dann `status::reply`; `App` bekommt ein Feld `flight: FlightView` (Standardwerte: alles 0).
- Die Sperren in MSP_STATUS kommen weiterhin aus `app.status`; der Aufrufer trägt sie dort ein.
- C-Seite: `mspProcessOutCommand` ist über eine Funktion des Orakels nicht direkt vorgesehen. Den Port über `fc.serial_rx`/`serial_tx` mit MSP-Rahmen ansprechen: UART mit MSP-Funktion in der Konfiguration (`msp_1_uart`), Aufgabe `fc.task("SERIAL")`; gelingt das nicht in wenigen Versuchen, die Antwort im Test aus den C-Variablen nach dem gezeigten Quelltext zusammensetzen und das im Test begründen.
- `Cargo.toml`: `bf-oracle-fc.workspace = true` unter `[dev-dependencies]`.

## Nicht im Umfang
- Motortest (MSP_SET_MOTOR), Füllen der Momentaufnahme in der Firmware

## Fertig wenn
- Alle Tests bestanden
