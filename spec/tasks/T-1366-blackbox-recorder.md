+++
id = "T-1366"
title = "Flugschreiber: Ablauf der Aufzeichnung"
status = "done"
layer = "core"
depends = ["T-1360", "T-1362", "T-1364"]
requirements = ["REQ-BBX-002"]
targets = []
paths = ["crates/bf-io/src/blackbox/recorder.rs", "crates/bf-io/tests/blackbox_recorder.rs"]
context = [
  "ref/betaflight/src/main/blackbox/blackbox.c:633-676",
  "ref/betaflight/src/main/blackbox/blackbox.c:1119-1157",
  "ref/betaflight/src/main/blackbox/blackbox.c:1162-1177",
  "ref/betaflight/src/main/blackbox/blackbox.c:1184-1198",
  "ref/betaflight/src/main/blackbox/blackbox.c:1198-1204",
  "ref/betaflight/src/main/blackbox/blackbox.c:1215-1227",
  "ref/betaflight/src/main/blackbox/blackbox.c:2022-2031",
  "ref/betaflight/src/main/blackbox/blackbox.c:2034-2044",
  "ref/betaflight/src/main/blackbox/blackbox.c:2092-2137",
  "ref/betaflight/src/main/blackbox/blackbox.c:2142-2348",
  "crates/bf-io/src/blackbox/mod.rs:112-119~",
  "crates/bf-io/src/blackbox/mod.rs:123-181~",
  "spec/tasks/T-1360-blackbox-header.md:40-81",
  "spec/tasks/T-1362-blackbox-frames.md:42-78",
  "spec/tasks/T-1364-blackbox-schedule.md:43-99",
  "crates/bf-io/src/blackbox/sysinfo.rs:842-847~",
  "crates/bf-io/tests/common/blackbox.rs",
]

[[test]]
id = "T-1366-1"
level = "host"
command = 'cargo test -p bf-io --test blackbox_recorder'
measure = 'ganze Aufzeichnungen Byte für Byte gleich C, 60 Flüge'
expect = 'gleich'
verifies = ["REQ-BBX-002"]
+++

# Flugschreiber: Ablauf der Aufzeichnung

## Ziel
Führt eine Aufzeichnung vom Scharfschalten bis zum Schliessen: Kopfzeilen, Rahmen, Pause, Ende, Löschen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Gemeinsame Typen stehen in `crates/bf-io/src/blackbox/mod.rs`, die Zahlenkodierung in `encoding`, die Feldtabellen in `fields`. Diese Dateien nicht ändern. Fehlt dort etwas, als Befund melden.
Fertig sind auch `header` (T-1360), `frames` (T-1362), `schedule` (T-1364) und `sysinfo`.

## Schnittstelle
```rust
/// C: blackboxState_e, gleiche Nummern
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum State { #[default] Disabled = 0, Stopped, PrepareLogFile, SendHeader, SendMainFieldHeader, SendGpsHHeader, SendGpsGHeader, SendSlowHeader, SendSysinfo, CacheFlush, Paused, Running, ShuttingDown, StartErase, Erasing, Erased }

/// Flugzustand in diesem Takt
#[derive(Clone, Copy, Debug, Default)]
pub struct Input<'a> {
    pub now_us: u32,
    /// C: millis()
    pub now_ms: u32,
    pub armed: bool,
    /// C: IS_RC_MODE_ACTIVE(BOXBLACKBOX), IS_RC_MODE_ACTIVE(BOXBLACKBOXERASE)
    pub log_switch: bool,
    pub erase_switch: bool,
    /// Ein Schalter für die Aufzeichnung ist eingerichtet. C: isModeActivationConditionPresent(BOXBLACKBOX)
    pub log_switch_present: bool,
    /// C: areMotorsRunning()
    pub motors_running: bool,
    /// Schnittstelle wird mit MSP geteilt. C: findSharedSerialPort(FUNCTION_BLACKBOX, FUNCTION_MSP)
    pub shared_with_msp: bool,
    /// C: getArmingBeepTimeMicros()
    pub arming_beep_us: u32,
    pub slow: SlowState,
    pub gps: GpsData,
    /// C: featureIsEnabled(FEATURE_GPS)
    pub gps_feature: bool,
    /// i_interval und p_interval setzt der Recorder. C: Eingaben von testBlackboxConditionUncached
    pub conditions: Inputs,
    pub motor_output_low: f32,
    /// C: getBatteryVoltageLatest()
    pub vbat: u16,
    /// i_interval, p_interval, vbat_logged und vbat_reference setzt der Recorder
    pub system: System<'a>,
}
/// Der Aufrufer piept zum Löschen. C: beeper(BEEPER_BLACKBOX_ERASE)
#[must_use]
pub struct Beep(pub bool);

pub struct Recorder { … }
impl Recorder {
    /// Bei `device == 0` in BlackboxConfig bleibt der Zustand Disabled. C: blackboxInit
    pub fn new(cfg: &Config, pid_looptime_us: u32) -> Self;
    pub fn state(&self) -> State;
    /// C: blackboxMayEditConfig
    pub fn may_edit_config(&self) -> bool;
    /// Einmal je Reglertakt. `load` füllt den Messpunkt, nur wenn einer gebraucht wird; die Zeit setzt der Recorder. C: blackboxUpdate
    pub fn update(&mut self, device: &mut impl Device, cfg: &Config, input: &Input<'_>, load: impl FnMut(&mut MainState)) -> Beep;
    /// Ereignis von aussen, nur während der Aufzeichnung. C: blackboxLogEvent
    pub fn event(&mut self, device: &mut impl Device, event: &Event);
    /// Beim Entschärfen. C: blackboxFinish
    pub fn finish(&mut self, device: &mut impl Device, now_ms: u32);
}
```

## Vorgaben
- Alle `#ifdef` gelten als eingeschaltet, ausser `USE_WING`, `USE_PITOT`, `USE_FLASH_TEST_PRBS`, `USE_BLACKBOX_VIRTUAL` und `UNIT_TEST`: diese Zweige entfallen.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `blackboxOpen` (Schnittstelle von MSP lösen) macht der Aufrufer, wenn `state()` von `Stopped` wechselt.
- Zeitvergleiche mit `now_ms`: C vergleicht mit `>` ohne Überlauf. Hier zählt die Differenz mit Vorzeichen: `(now_ms.wrapping_sub(start) as i32) > 100`. Vor dem Überlauf ist das Ergebnis gleich.
- `blackboxHeader` steht in `blackbox.c:128`: `"H Product:Blackbox flight data recorder by Nicholas Sherlock\nH Data version:2\n"`.
- Zustand `SendSysinfo`: je Takt eine Zeile aus `sysinfo::line`, aber nur, wenn `Budget::reserve` für 64 Bytes `true` liefert. Danach die geschriebenen Bytes vom Budget abziehen. Ein kleiner `Sink`, der zählt und weiterreicht, reicht dafür.
- `blackboxValidateConfig` entfällt: Bei `device` 0 ist der Zustand `Disabled`; ob ein Gerät da ist, sagt `Device::open`.
- `slowHistory`, `blackboxLastFlightModeFlags`, `blackboxLastArmingBeep` und `startedLoggingInTestMode` sind Felder. Geänderte S-Werte erkennt ein Vergleich von `SlowState`.
- `isBlackboxDeviceFull` prüft C nach jedem Takt, auch direkt nach dem Start.
- `mode` in `BlackboxConfig`: 0 normal, 1 Motortest, 2 immer.

## Tests
Testdatei beginnt mit `mod common;`. `common::blackbox::boot` startet C mit Aufzeichnung an UART3, `open` öffnet nur die Schnittstelle; was C schreibt, liefert `fc.serial_tx(PORT)`. C-Funktionen in `blackbox.c` heissen `"blackbox.c:name"`, auch die Variablen (`fc.read`, `fc.write`); sie sind alle `static`. Nach höchstens 1000 Bytes mit `fc.serial_tx` abholen.
- Ein `Device` für den Test: `free_space` 1024, `header_bytes_per_iteration` wie C (`blackbox_io.c:blackboxMaxHeaderBytesPerIteration`, `u8`, nach dem Start lesen), sammelt Bytes. C schreibt an UART3; `common::blackbox::update` liefert die Bytes je Takt. Je Takt vergleichen: Bytes und `state`.
- C-Eingaben: `common::apply(&fc, &FlightData)` für GPS, Schalter (`boxes`), Scharfzustand und Spannung; `blackbox.c:loadMainState` überschreibt den Messpunkt aus C-Variablen. Deshalb nach jedem Takt den Messpunkt aus C lesen und in `load` verwenden: C zuerst laufen lassen, dann `blackbox.c:blackboxHistory[1]` als `CMainState` lesen (nach einem Rahmen steht der neue Messpunkt an Stelle 1).
- `System` für beide Seiten gleich: Build-Angaben wie in `crates/bf-io/tests/blackbox_sysinfo.rs`, der Rest aus C gelesen oder mit `apply_system` gesetzt.
- 60 Flüge: scharf (`armingFlags`), 300 bis 3000 Takte nach dem Ende der Kopfzeilen, dabei Schalter `BOXBLACKBOX` (Bit 23) ein und aus, Betriebsarten, Signalverlust, GPS-Punkte ändern, dann `blackboxFinish` und weitere Takte bis `Stopped`. Verschiedene `sample_rate`, `mode`, `fields_disabled_mask`.
- nur Rust, feste Erwartung: Löschen (Pieptöne, Zustände 13 bis 15), Gerät voll in jedem Zustand, `open` liefert `false`, `end_log` und `flush_complete` brauchen mehrere Takte, Überlauf von `now_ms` und `now_us`

## Nicht im Umfang
- Geräte (T-1368), Einsammeln der Messwerte

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
