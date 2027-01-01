+++
id = "T-1235"
title = "Videosender: Ablauf und Schalter"
status = "done"
layer = "core"
depends = ["T-1215", "T-1230"]
requirements = ["REQ-VTX-001"]
targets = []
paths = ["crates/bf-io/src/vtx/control.rs", "crates/bf-io/tests/vtx_control.rs"]
context = [
  "ref/betaflight/src/main/io/vtx.c:80-299",
  "ref/betaflight/src/main/io/vtx_control.c:56-150",
  "ref/betaflight/src/main/fc/rc_controls.c:402-415",
  "ref/betaflight/src/main/drivers/vtx_table.h:44-56",
  "crates/bf-io/src/vtx/mod.rs",
  "crates/bf-io/src/vtx/common.rs:12-88",
  "crates/bf-io/src/vtx/table.rs:1-80",
  "crates/bf-config/src/gen_pg.rs:1671-1682",
  "crates/bf-io/tests/common/mod.rs:274-287",
  "crates/bf-io/tests/common/mod.rs:306-333",
  "crates/bf-io/tests/common/mod.rs:290-293",
  "crates/bf-io/tests/c_side.rs:282-292",
]

[[test]]
id = "T-1235-1"
level = "host"
command = 'cargo test -p bf-io --test vtx_control'
measure = 'Einstellungen und gesendete Bytes je Durchgang gegen C'
expect = 'gleich'
verifies = ["REQ-VTX-001"]
+++

# Videosender: Ablauf und Schalter

## Ziel
Überträgt Band, Kanal, Leistung und Pit-Modus an den Videosender und wertet Schalter und Knüppelbefehle aus.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Flugzustand für den Videosender
#[derive(Clone, Copy, Debug, Default)]
pub struct VtxState { pub armed: bool, pub ever_armed: bool, pub failsafe: bool, pub pit_switch: bool }
/// Übersteuerte Einstellungen. C: vtxGetSettings
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings { pub band: u8, pub channel: u8, pub power: u8, pub freq: u16 }
pub fn effective_settings(cfg: &VtxSettingsConfig, state: &VtxState) -> Settings;
/// C: isLowPowerDisarmed, auch für T-1236
pub fn low_power_disarmed(cfg: &VtxSettingsConfig, state: &VtxState) -> bool;
/// Nach dem Start: Frequenz aus Band und Kanal, `pitModeFreq` mindestens 5000. `true`: speichern. C: vtxInit
pub fn init_settings(cfg: &mut VtxSettingsConfig, table: &VtxTable) -> bool;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step { BandUp, BandDown, ChannelUp, ChannelDown }

pub struct VtxControl { … }        // VtxCommon, currentSchedule, prevPmSwitchState, locked
impl VtxControl {
    pub fn new() -> Self;
    /// Ein Durchgang. C: vtxUpdate; den Fall `cliMode` prüft der Aufrufer
    pub fn update(&mut self, cfg: &VtxSettingsConfig, state: &VtxState, input: &VtxInput, dev: &mut dyn VtxDevice, port: &mut dyn Serial);
    /// `active(aux, start, end)`: C isRangeActive. C: vtxUpdateActivatedChannel
    pub fn apply_switches(&mut self, cfg: &mut VtxSettingsConfig, vtx: &VtxConfig, armed: bool, active: &dyn Fn(u8, u8, u8) -> bool);
    /// Knüppelbefehl. C: vtxUpdateBandAndChannel
    pub fn step(&mut self, cfg: &mut VtxSettingsConfig, table: &VtxTable, armed: bool, step: Step);
    pub fn common(&self) -> &VtxCommon;
}
```

## Vorgaben
- Reihenfolge je Durchgang wie in C: höchstens eine Änderung, der Zähler läuft über alle vier Schritte weiter.
- Der Vergleich in `vtxProcessStateUpdate` betrifft hier nur `band`, `channel`, `power`, `freq`; die übrigen Felder sind in C immer gleich.
- Ist der Videosender scharf und nichts offen, wird `process` nicht gerufen.
- Die Sperre nach dem ersten Scharfschalten gilt bis zum Neustart. Sie wird auch in `step` und `apply_switches` gesetzt.
- Mehrere aktive Schalterbedingungen: alle anwenden, die letzte gewinnt.
- `C-FIX(F-071)`: `step` bleibt zwischen 1 und der Zahl der Bänder und Kanäle der Tabelle; am Rand ändert sich nichts. Bei leerer Tabelle ändert sich ebenfalls nichts.
- `vtxCycleBandOrChannel`, `vtxCyclePower` und der Taster gehören zum RTC6705 und entfallen.

## Tests
Testdatei beginnt mit `mod common;`. Start mit `boot_vtx(4, …)` (Tramp) und `boot_vtx(3, …)` (SmartAudio) mit `vtx_table`. In C `vtxUpdate` rufen, in Rust `update` mit dem Gerät aus `vtx/tramp.rs` oder `vtx/smartaudio.rs`.
- 100 Abläufe mit je 400 Durchgängen, Abstand 1 bis 300 ms; dazwischen ändern sich Einstellungen, `armingFlags` (Bit 0 scharf, Bit 1 schon einmal scharf), Pit-Schalter, Ausfall des Empfängers. Antworten des Geräts bilden die Tests von T-1220 und T-1230 nach
- je Durchgang gleich: gesendete Bytes und die Einstellungen (`vtxSettingsConfig_System`, 12 Bytes)
- alle Werte von `lowPowerDisarm` 0 bis 2, `pitModeFreq` 0, 4000 und 5600, Band 0 mit Frequenz
- `apply_switches` mit 0 bis 10 Bedingungen gegen `vtxUpdateActivatedChannel`, Schaltkanäle über `rcData` setzen
- `step` innerhalb der Grenzen gegen C, an den Grenzen eigener Test (F-071)

## Nicht im Umfang
- RTC6705, Spektrum-Steuerung, Speichern der Konfiguration

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
