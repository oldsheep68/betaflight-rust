+++
id = "T-1350"
title = "OSD: Werte der Statistik nach dem Flug"
status = "done"
layer = "core"
depends = ["T-1330", "T-1340"]
requirements = ["REQ-OSD-002"]
targets = []
paths = ["crates/bf-io/src/osd/stats.rs", "crates/bf-io/tests/osd_stats.rs"]
context = [
  "ref/betaflight/src/main/osd/osd.c:114-120",
  "ref/betaflight/src/main/osd/osd.c:632-649",
  "ref/betaflight/src/main/osd/osd.c:652-665",
  "ref/betaflight/src/main/osd/osd.c:668-671",
  "ref/betaflight/src/main/osd/osd.c:673-771",
  "ref/betaflight/src/main/osd/osd.c:839-1100",
  "ref/betaflight/src/main/osd/osd.c:196-228",
  "crates/bf-io/src/osd/mod.rs:255-297",
  "crates/bf-io/src/osd/mod.rs:622-645",
  "crates/bf-io/src/osd/mod.rs:310-363",
  "crates/bf-io/src/osd/mod.rs:505-617",
  "crates/bf-io/src/osd/mod.rs:649-716",
  "crates/bf-io/src/data.rs:109-142",
  "crates/bf-io/tests/common/osd.rs:343-390",
]

[[test]]
id = "T-1350-1"
level = "host"
command = 'cargo test -p bf-io --test osd_stats'
measure = 'Statistikwerte und Zeilen gleich C über 20000 Zustände'
expect = 'gleich'
verifies = ["REQ-OSD-002"]
+++

# OSD: Werte der Statistik nach dem Flug

## Ziel
Sammelt im Flug Höchst- und Tiefstwerte und bildet daraus die Zeilen der Statistik, die nach dem Entschärfen erscheint.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `crates/bf-io/src/osd/mod.rs` ist fertig: Zeichen, Elementnummern, [`Text`], [`Element`], [`Input`]. Nicht ändern.
Fertig sind auch `format` (T-1330), `labels::clock` (T-1340) und `render::Renderer` (T-1346).

## Schnittstelle
```rust
/// Höchst- und Tiefstwerte eines Fluges. C: statistic_t
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub armed_time_us: u32,
    pub max_speed: i32,
    pub min_voltage: i32,
    pub end_voltage: u16,
    pub max_current: i32,
    pub min_rssi: u8,
    pub max_altitude: i32,
    pub max_distance: u16,
    pub max_g_force: f32,
    /// Motor ab 1, 0 = unbekannt
    pub max_esc_temp_ix: i16,
    pub max_esc_temp: i16,
    pub max_esc_rpm: i32,
    pub min_link_quality: u16,
    pub min_rssi_dbm: i16,
    pub min_rsnr: i16,
}
impl Stats {
    /// `link_source` ist `Values::link_source`. C: osdResetStats
    pub fn reset(&mut self, link_source: u8);
    /// Ein Takt im Flug; `g_force` ist der zuletzt berechnete Wert. C: osdUpdateStats
    pub fn update(&mut self, input: &Input, totals: &Totals, g_force: f32);
}
/// Akku- oder Zellenspannung je nach Einstellung. C: getStatsVoltage
pub fn voltage(input: &Input) -> u16;
/// Eine Zeile: Beschriftung und Wert
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line { pub label: &'static str, pub value: Text }
/// Zeile zu `stat` aus [`stat`]; `None`: entfällt. Beim Datum ist `label` leer. C: osdDisplayStat
pub fn line(stat: u8, stats: &Stats, input: &Input, totals: &Totals) -> Option<Line>;
```

## Vorgaben
- Felder in `Totals` und `Values` nennen ihre C-Funktion. Alle `#ifdef` gelten als eingeschaltet, auch Rundenzeiten (`input.lap`, ohne Wert `"  -.--"`).
- `FEATURE_GPS` ist `input.data.feature(1 << 7)`, `FEATURE_ESC_SENSOR` Bit 27. `currentMeterSource != NONE` ist `battery.amperage_configured`. `getRssiPercent` ist `input.rssi_percent()`.
- Mit `FEATURE_ESC_SENSOR` kommt die Drehzahl aus `esc.combined` über `EscData::rpm`, sonst aus `totals.dshot_rpm`, wenn `values.dshot_enabled`. `lrintf` ist `libm::rintf(x) as i32`.
- `C-FIX(F-078)`: Entfernung `u16`. `C-FIX(F-081)`: Strom `i32`. `C-FIX(F-080)`: Datum immer mit Darstellung 0; ohne Uhr `"NO RTC"`.
- `CRSF_RSSI_MAX` ist 0, `CRSF_SNR_MAX` ist 20.
- Flugschreiber: Zeile nur bei `log_device` 1 oder 2; `"FAULT"`, wenn `values.log_working` 0 ist, sonst `log_used_percent` und `%`. Nummer nur, wenn `values.log_number >= 0`.
- `SYM_…` stehen in `symbol`. Keine Zeile ist länger als `Text::MAX`.

## Tests
Testdatei beginnt mit `mod common;` und `use common::osd::*;`. Ablauf: `boot_osd`, dann je Runde neue Einstellungen mit `set_osd` und `random_osd_config`, `random_scene` setzt den Zustand in C und liefert ihn für Rust, `osd_input` baut die Eingabe. `random_totals` setzt und liefert die übrigen Werte.
- `osdResetStats`, dann je Flug 20 Takte `osdUpdateStats` (`fc.call("osd.c:…")`) gegen `update`; danach die Felder von `osd.c:stats` (`statistic_t`, `osd/osd.h:435`) gegen `Stats`. Eingaben bei Entfernung über 32767 m und Strom über 327,67 A getrennt prüfen: dort gilt der Wert aus Rust.
- alle Zeilen: `bf_screen_clear`, dann `osd.c:osdDisplayStat(i32, u8 zeile) -> bool`. In C steht die Beschriftung ab Spalte 13, `:` in Spalte 31, der Wert ab Spalte 33 (`c_cells`, 53 Spalten); das Datum allein ab Spalte 13. Vorher `osdSetActiveElementTypeForTest(0)`.
- nur Rust, feste Erwartung: Flugschreiber, Rundenzeiten, F-078, F-080, F-081

## Nicht im Umfang
- Anordnung auf dem Bildschirm, Ablauf (T-1352)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
