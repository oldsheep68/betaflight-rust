+++
id = "T-965"
title = "Akku: Zellenzahl, Warnungen, Leistungsgrenze"
status = "done"
layer = "core"
depends = ["T-960"]
requirements = ["REQ-BAT-001"]
targets = []
paths = ["crates/bf-sensors/src/battery.rs", "crates/bf-sensors/tests/battery.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-sensors/src/voltage.rs:1-30~",
  "crates/bf-config/src/gen_pg.rs:808-822",
  "crates/bf-config/src/gen_pg.rs:502-512",
  "ref/betaflight/src/main/sensors/battery.h:28-110",
  "ref/betaflight/src/main/sensors/battery.c:205-365",
  "ref/betaflight/src/main/sensors/battery.c:407-432",
  "ref/betaflight/src/main/sensors/battery.c:562-587",
]

[[test]]
id = "T-965-1"
level = "host"
command = 'cargo test -p bf-sensors --test battery'
measure = 'Entladekurven 1S bis 8S, An- und Abstecken, Profilwechsel, Leistungsgrenze gegen C'
expect = 'alle Zustände gleich'
verifies = ["REQ-BAT-001"]
+++

# Akku: Zellenzahl, Warnungen, Leistungsgrenze

## Ziel
Erkennt den Akku, zählt die Zellen und warnt bei niedriger Spannung oder verbrauchter Kapazität.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)] #[repr(u8)] pub enum BatteryState { Ok, Warning, Critical, NotPresent, Init }
pub struct Battery { pub cell_count: u8, pub state: BatteryState, pub voltage_state: BatteryState, pub consumption_state: BatteryState, pub cutoff: Option<u8>, pub watt_hours: f32, … }
impl Battery {
    pub fn new() -> Self;
    /// nur entschärft aufrufen. `Some(zellen)`: neu erkannt; der Aufrufer wählt das PID-Profil und setzt den Drehzahlbegrenzer zurück
    pub fn update_presence(&mut self, v: &VoltageMeter, cfg: &BatteryConfig, p: &BatteryProfiles) -> Option<u8>;
    pub fn update_states(&mut self, now_us: u32, now_ms: u32, v: &VoltageMeter, mah: i32, cfg: &BatteryConfig, p: &BatteryProfiles);
    pub fn change_profile(&mut self, v: &VoltageMeter, cfg: &BatteryConfig, old: &BatteryProfiles, new: &BatteryProfiles);
    pub fn percent(&self, v: &VoltageMeter, mah: i32, p: &BatteryProfiles) -> u8;
    pub fn average_cell(&self, v: &VoltageMeter) -> u16;  pub fn sag_cell(&self, v: &VoltageMeter) -> u16;
}
```

## Vorgaben
- `cutoff` ist `Some(Prozent)`, sobald `lowVoltageCutoff.enabled`; bleibt bis zum Neustart, nur die Prozentzahl geht beim Anstecken auf 100.
- Reihenfolge der Zustände zählt: `state` ist das grössere aus Spannung und Verbrauch.
- `lastVoltageChangeMs` ist `static` und startet bei 0.
- `LVC_AFFECT_TIME` 10 s; `cmp32(…) * (100 - lvc)` in `i32`.
- `vbatmaxcellvoltage == 0` nur in beschädigter Konfiguration: 1 Zelle, kein Panic.
- `mAhDrawnPrev` ist `static`.
- Pieptöne der Warnungen macht der Aufrufer.
- C-Seite: Variablen `voltageMeter` (Aufbau in `voltage.h`: `displayFiltered`, `voltageStablePrevFiltered` u16, Bits, Zeit, `unfiltered`, `sagFiltered`), `currentMeter`, `batteryCellCount` (`u8`), `voltageState`, `consumptionState`, `batteryState` (`u8`), `lowVoltageCutoff` (`{ bool; u8; u32 }`), `wattHoursDrawn` (`f32`). Funktionen `batteryUpdatePresence()`, `batteryUpdateStates(u32)`, `changeBatteryProfile(u8)`. Zeit mit `fc.set_time`. Offsets im Test einmal mit bekannten Werten bestätigen.

## Nicht im Umfang
- Messung, Anzeige

## Fertig wenn
- Alle Tests bestanden
