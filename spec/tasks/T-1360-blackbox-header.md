+++
id = "T-1360"
title = "Flugschreiber: Bedingungen und Feldbeschreibung"
status = "done"
layer = "core"
depends = ["T-1205"]
requirements = ["REQ-BBX-002"]
targets = []
paths = ["crates/bf-io/src/blackbox/header.rs", "crates/bf-io/tests/blackbox_header.rs"]
context = [
  "ref/betaflight/src/main/blackbox/blackbox.c:498-501",
  "ref/betaflight/src/main/blackbox/blackbox.c:503-616",
  "ref/betaflight/src/main/blackbox/blackbox.c:618-626",
  "ref/betaflight/src/main/blackbox/blackbox.c:1393-1489",
  "crates/bf-io/src/blackbox/mod.rs:17-63~",
  "crates/bf-io/src/blackbox/mod.rs:69-76",
  "crates/bf-io/src/blackbox/mod.rs:123-181~",
  "crates/bf-io/src/blackbox/fields.rs:1-34~",
  "crates/bf-io/tests/common/blackbox.rs",
  "crates/bf-common/src/printf.rs:8-14~",
]

[[test]]
id = "T-1360-1"
level = "host"
command = 'cargo test -p bf-io --test blackbox_header'
measure = 'Bedingungen und Kopfzeilen Byte für Byte gegen C, 2000 Einstellungen'
expect = 'gleich'
verifies = ["REQ-BBX-002"]
+++

# Flugschreiber: Bedingungen und Feldbeschreibung

## Ziel
Legt fest, welche Felder aufgezeichnet werden, und beschreibt sie in den Kopfzeilen `H Field …`.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Gemeinsame Typen stehen in `crates/bf-io/src/blackbox/mod.rs`, die Zahlenkodierung in `encoding`, die Feldtabellen in `fields`. Diese Dateien nicht ändern. Fehlt dort etwas, als Befund melden.

## Schnittstelle
```rust
/// Woraus sich die Bedingungen ergeben
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    /// C: blackboxConfig()->fields_disabled_mask
    pub disabled_mask: u32,
    pub motor_count: u8,
    /// C: useDshotTelemetry
    pub dshot_telemetry: bool,
    /// C: hasServos()
    pub servos: bool,
    /// Bits aus crate::data::sensors
    pub sensors: u32,
    /// C: batteryConfig()->voltageMeterSource, currentMeterSource
    pub voltage_meter: u8,
    pub current_meter: u8,
    /// C: isRssiConfigured()
    pub rssi_configured: bool,
    pub debug_mode: u8,
    /// C: currentPidProfile->pid[i].D
    pub pid_d: [u8; 3],
    pub i_interval: i16,
    pub p_interval: i8,
}
impl Inputs {
    /// `field` aus super::field. C: isFieldEnabled
    pub fn enabled(&self, field: u8) -> bool;
    /// C: blackboxBuildConditionCache
    pub fn conditions(&self) -> Conditions;
}

/// Schreibt die Beschreibung einer Rahmenart stückweise. C: xmitState, needComma
#[derive(Clone, Copy, Debug, Default)]
pub struct FieldSender { … }
impl FieldSender {
    pub fn new() -> Self;
    /// Einmal je Takt; `true`: es kommt noch mehr. `main` ist die Rahmenart, `delta` die des zugehörigen P-Rahmens. C: sendFieldDefinition
    pub fn send(&mut self, main: u8, delta: Option<u8>, fields: &[Field], conditions: Conditions, device: &mut impl Device, budget: &mut Budget) -> bool;
}
```

## Vorgaben
- Alle `#ifdef` gelten als eingeschaltet, ausser `USE_WING`, `USE_PITOT`, `USE_FLASH_TEST_PRBS`, `USE_BLACKBOX_VIRTUAL` und `UNIT_TEST`: diese Zweige entfallen.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `CURRENT_METER_NONE` ist 0, `CURRENT_METER_VIRTUAL` ist 2, `VOLTAGE_METER_NONE` ist 0, `DEBUG_NONE` ist 0.
- `Field::columns[i]` ist die Zahl für Kopfzeile `i + 1` (`signed`, `predictor`, `encoding`, dann die zwei des P-Rahmens). Ohne `delta` vier Kopfzeilen, sonst sechs.
- Felder ohne Bedingung haben `condition::ALWAYS`, deshalb fällt der Fall `NULL` weg.
- Budget: `Budget::reserve` prüft nur. Abgezogen wird wie in C mal die geschätzte Länge (Felder), mal die geschriebene (Zeilenanfang), mal 1 (Zeilenende).
- `RANGEFINDER` hängt wie in C am Sensor und an der Feldgruppe `ALTITUDE`.

## Tests
Testdatei beginnt mit `mod common;`. `common::blackbox::boot` startet C mit Aufzeichnung an UART3, `open` öffnet nur die Schnittstelle; was C schreibt, liefert `fc.serial_tx(PORT)`. C-Funktionen in `blackbox.c` heissen `"blackbox.c:name"`, auch die Variablen (`fc.read`, `fc.write`); sie sind alle `static`. Nach höchstens 1000 Bytes mit `fc.serial_tx` abholen.
- Bedingungen: 2000 zufällige `Inputs`. In C setzen: `fc.set_pg`/`fc.set_config` für `BlackboxConfig`, `BatteryConfig` und `PidProfiles`, `fc.set_field("mixerRuntime.motorCount", …)`, `"useDshotTelemetry"`, `"debugMode"`, `"enabledSensors"` (`u32`), Intervalle in `blackbox.c`. `hasServos()` und `isRssiConfigured()` aus C lesen und als Eingabe nehmen. Danach `blackbox.c:blackboxBuildConditionCache` und `blackbox.c:blackboxConditionCache` (`u64`) vergleichen. C kennt im Vergleichsbuild `RANGEFINDER` nicht: dieses Bit nur gegen feste Erwartungen prüfen.
- Kopfzeilen: der Ablauf von C über `common::blackbox::update`, bis `state` 9 (`CACHE_FLUSH`) erreicht ist; daraus nur die Zeilen `H Field`. Rust: `FieldSender` mit `MAIN` (`b'I'`, `Some(b'P')`), `SLOW` (`b'S'`), mit GPS (`FEATURE_GPS`, Bit 7 in `FeatureConfig`) dazwischen `GPS_HOME` (`b'H'`) und `GPS` (`b'G'`). 40 verschiedene `fields_disabled_mask`.
- Budget und Takt: ein eigenes `Device` im Test mit wechselndem `free_space` (0 bis 200) und `header_bytes_per_iteration` 1 bis 64. Je Takt `Budget::replenish`, dann `send`. In C dieselben Werte in `blackboxHeaderBudget` (global, `i32`) schreiben, `blackbox.c:sendFieldDefinition` aufrufen und nach jedem Aufruf Bytes, Rückgabe und Budget vergleichen. Signatur: `extern "C" fn(u8, u8, *const c_void, *const c_void, i32, *const u8, *const u8) -> bool`; Feldtabelle in C `blackbox.c:blackboxMainFields`, ein Eintrag 16 Bytes (Zeiger, `i8`, 6 mal `u8`), `condition` an Stelle 14.

## Nicht im Umfang
- Zustände der Aufzeichnung, Datenrahmen, Systemangaben (fertig in `sysinfo`)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
