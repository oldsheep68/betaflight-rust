+++
id = "T-1362"
title = "Flugschreiber: Datenrahmen"
status = "done"
layer = "core"
depends = ["T-1205", "T-1240"]
requirements = ["REQ-BBX-002"]
targets = []
paths = ["crates/bf-io/src/blackbox/frames.rs", "crates/bf-io/tests/blackbox_frames.rs"]
context = [
  "ref/betaflight/src/main/blackbox/blackbox.c:678-834",
  "ref/betaflight/src/main/blackbox/blackbox.c:836-849",
  "ref/betaflight/src/main/blackbox/blackbox.c:851-1017",
  "ref/betaflight/src/main/blackbox/blackbox.c:1021-1039",
  "ref/betaflight/src/main/blackbox/blackbox.c:1230-1240",
  "ref/betaflight/src/main/blackbox/blackbox.c:1242-1278",
  "crates/bf-io/src/blackbox/mod.rs:17-63~",
  "crates/bf-io/src/blackbox/mod.rs:69-119~",
  "spec/tasks/T-1205-blackbox-encoding.md:36-50",
  "crates/bf-io/src/data.rs:62-104",
  "crates/bf-io/tests/common/blackbox.rs",
  "crates/bf-io/src/gps/time.rs:83-86~",
]

[[test]]
id = "T-1362-1"
level = "host"
command = 'cargo test -p bf-io --test blackbox_frames'
measure = 'je Rahmenart Bytes gleich C, 3000 zufällige Folgen'
expect = 'gleich'
verifies = ["REQ-BBX-002"]
+++

# Flugschreiber: Datenrahmen

## Ziel
Schreibt Messpunkte als I-, P-, S-, H- und G-Rahmen. P-Rahmen enthalten nur Unterschiede zu den letzten beiden Messpunkten.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Gemeinsame Typen stehen in `crates/bf-io/src/blackbox/mod.rs`, die Zahlenkodierung in `encoding`, die Feldtabellen in `fields`. Diese Dateien nicht ändern. Fehlt dort etwas, als Befund melden.

## Schnittstelle
```rust
/// Bleibt während einer Aufzeichnung gleich
#[derive(Clone, Copy, Debug, Default)]
pub struct Layout {
    pub conditions: Conditions,
    pub motor_count: u8,
    /// C: lrintf entfällt, C rechnet `motor[0] - getMotorOutputLow()` in f32
    pub motor_output_low: f32,
    /// Spannung beim Start. C: vbatReference
    pub vbat_reference: u16,
}
/// Die letzten drei Messpunkte und die zuletzt geschriebenen GPS-Daten
pub struct Frames { … }
impl Frames {
    pub const fn new() -> Self;
    /// Beginn einer Aufzeichnung: C setzt Zeiger zurück und löscht gpsHistory, die Messpunkte bleiben. C: Teil von blackboxStart
    pub fn start(&mut self);
    /// Hier trägt der Aufrufer den neuen Messpunkt ein. C: *blackboxHistory[0]
    pub fn current(&mut self) -> &mut MainState;
    /// C: writeIntraframe
    pub fn intra(&mut self, out: &mut impl Sink, layout: &Layout, iteration: u32);
    /// C: writeInterframe
    pub fn inter(&mut self, out: &mut impl Sink, layout: &Layout);
    /// C: writeSlowFrame ohne den Zähler
    pub fn slow(out: &mut impl Sink, state: &SlowState);
    /// C: writeGPSHomeFrame
    pub fn gps_home(&mut self, out: &mut impl Sink, gps: &GpsData);
    /// `use_3d`: GpsConfig::gps_use_3d_speed. C: writeGPSFrame
    pub fn gps(&mut self, out: &mut impl Sink, layout: &Layout, gps: &GpsData, use_3d: bool, now_us: u32);
    /// Startpunkt hat sich seit dem letzten H-Rahmen geändert. C: erster Teil von blackboxShouldLogGpsHomeFrame
    pub fn home_changed(&self, gps: &GpsData) -> bool;
    /// Satellitenzahl oder Position haben sich seit dem letzten G-Rahmen geändert. C: Bedingung in blackboxLogIteration
    pub fn position_changed(&self, gps: &GpsData) -> bool;
}
```

## Vorgaben
- Alle `#ifdef` gelten als eingeschaltet, ausser `USE_WING`, `USE_PITOT`, `USE_FLASH_TEST_PRBS`, `USE_BLACKBOX_VIRTUAL` und `UNIT_TEST`: diese Zweige entfallen.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Ob Motoren aufgezeichnet werden, sagt `AT_LEAST_MOTORS_1`. `// C-FIX(F-084)`: Ohne Motoren schreibt der I-Rahmen keinen Motorwert, C schreibt trotzdem `motor[0]`.
- `motor[0] - getMotorOutputLow()` ist in C `float`, danach Umwandlung in `uint32_t`: negative Werte werden auf dem Board 0, `as u32` macht dasselbe. Der PC-Build von C rechnet dort anders, siehe Tests.
- `erpm` nach `MOTOR_1_HAS_RPM + x`, D-Anteil nach `NONZERO_PID_D_0 + x`; `surface` nach `RANGEFINDER` an derselben Stelle wie in C, im I- und im P-Rahmen.
- Ausdrücke mit `int16_t` rechnet C in `int`: Der Mittelwert der letzten zwei Messpunkte ist `(a + b) / 2` in `i32`, gerundet zur Null.
- `tag2_3s32`, `tag8_4s16`, `tag8_8svb` aus `encoding`; die P-Werte für Spannung bis RSSI kommen alle in ein einziges `tag8_8svb`.
- Datum: `gps::time::to_epoch`, bei `date_valid == 0` ist der Wert 0.

## Tests
Testdatei beginnt mit `mod common;`. `common::blackbox::boot` startet C mit Aufzeichnung an UART3, `open` öffnet nur die Schnittstelle; was C schreibt, liefert `fc.serial_tx(PORT)`. C-Funktionen in `blackbox.c` heissen `"blackbox.c:name"`, auch die Variablen (`fc.read`, `fc.write`); sie sind alle `static`. Nach höchstens 1000 Bytes mit `fc.serial_tx` abholen.
- C-Zustand: `blackbox.c:blackboxStart` aufrufen (öffnet die Schnittstelle selbst; vorher kein `open`), dann `blackbox.c:blackboxConditionCache` (`u64`), `blackbox.c:vbatReference`, `mixerRuntime.motorCount` und `mixerRuntime.motorOutputLow` (`fc.set_field`) setzen. Den Messpunkt schreibt der Test mit `c_main_state` an die Adresse, die in `blackbox.c:blackboxHistory` an erster Stelle steht (`fc.read::<usize>`), vor jedem Aufruf neu lesen. Dann `writeIntraframe` oder `writeInterframe`.
- 3000 Folgen zu 1 I- und 5 P-Rahmen: Bedingungen zufällig, auch alle und keine, Werte mal klein (±3), mal voll zufällig; danach dieselben Folgen mit anderer Motorzahl 1 bis 8. `blackboxIteration` (`u32`) in C mitsetzen.
- `motor[0]` nie unter `motor_output_low` im Vergleich mit C; darunter eigener Test: 0.
- H- und G-Rahmen: `common::apply` überträgt `FlightData` mit zufälligem `gps`; Funktionen `writeGPSHomeFrame` und `writeGPSFrame(u64)`. `gps_use_3d_speed` in `GpsConfig` mit 0 und 1. Danach `home_changed` und `position_changed` gegen feste Erwartungen: je ein Feld geändert.
- S-Rahmen: `slowHistory` (gepackt, 8 Bytes) in C schreiben, `writeSlowFrame`.
- nur Rust: F-084, `surface`

## Nicht im Umfang
- Messwerte einsammeln (`loadMainState`), Reihenfolge der Rahmen

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
