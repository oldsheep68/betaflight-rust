+++
id = "T-960"
title = "Akku: Spannung und Strom aus Rohwerten"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-BAT-001"]
targets = []
paths = ["crates/bf-sensors/src/voltage.rs", "crates/bf-sensors/src/current.rs", "crates/bf-sensors/tests/voltage.rs", "crates/bf-sensors/tests/current.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-common/src/filter.rs:120-172",
  "crates/bf-config/src/gen_pg.rs:2341-2345",
  "crates/bf-config/src/gen_pg.rs:2331-2334",
  "crates/bf-config/src/gen_pg.rs:2321-2324",
  "crates/bf-config/src/gen_pg.rs:808-822",
  "ref/betaflight/src/main/sensors/voltage.h:25-50",
  "ref/betaflight/src/main/sensors/voltage.c:161-202",
  "ref/betaflight/src/main/sensors/voltage.c:220-247",
  "ref/betaflight/src/main/sensors/voltage.c:367-386",
  "ref/betaflight/src/main/sensors/current.c:112-132",
  "ref/betaflight/src/main/sensors/current.c:141-162",
  "ref/betaflight/src/main/sensors/current.c:186-198",
]

[[test]]
id = "T-960-1"
level = "host"
command = 'cargo test -p bf-sensors --test voltage'
measure = 'alle 4096 Rohwerte mit 200 Einstellungen gegen C, Filter und Stabilität'
expect = 'gleich'
verifies = ["REQ-BAT-001"]

[[test]]
id = "T-960-2"
level = "host"
command = 'cargo test -p bf-sensors --test current'
measure = 'feste Beispiele ADC, virtueller Zähler gegen C über 10 min'
expect = 'gleich'
verifies = ["REQ-BAT-001"]
+++

# Akku: Spannung und Strom aus Rohwerten

## Ziel
Akkuspannung in 0,01 V, Strom in 0,01 A und verbrauchte mAh.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// voltage.rs
#[derive(Clone, Copy, Debug, Default, PartialEq)] pub struct VoltageMeter { pub display: u16, pub unfiltered: u16, pub sag: u16, … }   // dazu Stabilitätsbits
impl VoltageMeter { pub fn reset(&mut self); pub fn stable_update(&mut self, now_ms: u32); pub fn is_stable(&self) -> bool; }
pub fn adc_to_voltage(raw: u16, cfg: &VoltageSensorADCConfig, vref_mv: u16) -> u16;
pub struct VoltageAdc { … }
impl VoltageAdc { pub fn new(bat: &BatteryConfig, sag: bool) -> Self; pub fn refresh(&mut self, raw: u16, cfg: &VoltageSensorADCConfig, vref_mv: u16, out: &mut VoltageMeter); }
// current.rs
#[derive(Clone, Copy, Debug, Default, PartialEq)] pub struct CurrentMeter { pub latest: i32, pub amperage: i32, pub mah: i32 }
pub struct CurrentSensor { … }
impl CurrentSensor {
    pub fn new(bat: &BatteryConfig) -> Self;
    pub fn adc(&mut self, raw: u16, cfg: &CurrentSensorADCConfig, vref_mv: u16, delta_us: i32) -> CurrentMeter;
    pub fn virtual_meter(&mut self, cfg: &CurrentSensorVirtualConfig, armed: bool, low_and_stop: bool, throttle_permille: i32, delta_us: i32) -> CurrentMeter;
}
```

## Vorgaben
- Teiler 0 (`vbatresdivval`, `vbatresdivmultiplier`) kommt nur in beschädigten Konfigurationen vor: Ergebnis 0 wie die Division auf dem Cortex-M, kein Panic.
- Ganzzahlrechnung in `u32` beziehungsweise `i32`, Reihenfolge wie C, mit `wrapping_mul` wo Überlauf möglich ist.
- Filter: gerechnet wird mit dem Rohwert, erst danach die Umrechnung. Das Ergebnis des Filters wird nach `u16` abgeschnitten.
- `sag` wahr: Aufgabe läuft mit 200 Hz, sonst 50 Hz (`FAST_VOLTAGE_TASK_FREQ_HZ`, `SLOW_VOLTAGE_TASK_FREQ_HZ`). `GET_BATTERY_LPF_FREQUENCY(p)` ist `1 / (p / 10.0f)`.
- `mAhDrawnF` ist `f32`, der Zuwachs wird in `f32` gerechnet: `(amperage * delta_us) as f32 / (100.0 * 1000.0 * 3600.0)`, das Produkt in `i32`.
- C-Seite: `voltageAdcToVoltage(u16, *const u8) -> u16` (Struktur drei Bytes: Skala, Teiler, Multiplikator) mit 3300 mV; `voltageStableUpdate(*mut u8)`, `voltageIsStable(*mut u8) -> bool` mit `voltageMeter_t` aus `voltage.h`; `currentMeterVirtualRefresh(i32, bool, bool, i32)` und Variable `currentMeterVirtualState`. Der ADC-Teil des Stroms fehlt im Orakel: Beispiele von Hand rechnen und die Rechnung im Test zeigen (Skala 400, Rohwert 2048 → 1650 mV → 4125).

## Nicht im Umfang
- Messung per ADC, Zähler der Regler (ESC), Strom über MSP

## Fertig wenn
- Alle Tests bestanden
