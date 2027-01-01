+++
id = "T-1305"
title = "Verstellung im Flug"
status = "done"
layer = "core"
depends = ["T-520"]
requirements = ["REQ-ADJ-001"]
targets = []
paths = ["crates/bf-core/src/adjustments.rs", "crates/bf-core/tests/adjustments.rs"]
context = [
  "ref/betaflight/src/main/fc/rc_adjustments.h:30-65",
  "ref/betaflight/src/main/fc/rc_adjustments.c:112-119",
  "ref/betaflight/src/main/fc/rc_adjustments.c:155-163",
  "ref/betaflight/src/main/fc/rc_adjustments.c:203-246",
  "ref/betaflight/src/main/fc/rc_adjustments.c:249-286",
  "ref/betaflight/src/main/fc/rc_adjustments.c:289-452",
  "ref/betaflight/src/main/fc/rc_adjustments.c:581-911",
  "crates/bf-config/src/gen_pg.rs:470-484",
  "crates/bf-config/src/gen_pg.rs:310-319",
  "crates/bf-flight/src/shared.rs:258-310",
  "crates/bf-oracle-fc/tests/modules.rs:133-163",
]

[[test]]
id = "T-1305-1"
level = "host"
command = 'cargo test -p bf-core --test adjustments'
measure = 'Werte und Meldungen gegen C'
expect = 'gleich'
verifies = ["REQ-ADJ-001"]
+++

# Verstellung im Flug

## Ziel
Ändert Reglerwerte und Profile über Schalter und Drehregler der Fernsteuerung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Die Funktionsnummern stehen in `adjustmentFunction_e`, fortlaufend ab 0.

## Schnittstelle
```rust
/// Rückwirkungen auf den Rest der Firmware
pub trait AdjustHost {
    fn beep(&mut self, count: u8);                      // C: beeperConfirmationBeeps
    fn log(&mut self, function: u8, value: i32);        // C: blackboxLogInflightAdjustmentEvent
    fn pid_changed(&mut self);                          // C: pidInitConfig
    fn rates_changed(&mut self);                        // C: initRcProcessing
    fn config_dirty(&mut self);                         // C: setConfigDirty
    fn rate_profile(&self) -> u8;
    fn select_rate_profile(&mut self, index: u8);
    fn battery_profile(&self) -> u8;
    fn select_battery_profile(&mut self, index: u8);
    /// PID_AUDIO, OSD_PROFILE, LED_PROFILE, LED_DIMMER: `position` wie in C, Vergleich mit dem alten Wert macht der Host
    fn select_other(&mut self, function: u8, position: u8);
}
pub struct Adjustments { … }
impl Adjustments {
    pub const fn new() -> Self;
    pub fn ranges_changed(&mut self);                   // C: activeAdjustmentRangeReset
    /// C: processRcAdjustments
    #[allow(clippy::too_many_arguments)]
    pub fn process<H: AdjustHost>(&mut self, now_ms: u32, sh: &Shared, midrc: u16, six_pos_rate_profile: bool,
        ranges: &[AdjustmentRanges; 30], rates: &mut ControlRateProfiles, pid: &mut PidProfiles, host: &mut H);
    pub fn osd_name(&self) -> Option<&'static str>;     // C: getAdjustmentsRangeName
    pub fn osd_value(&self) -> i32;                     // C: getAdjustmentsRangeValue, Anfang -1
}
```

## Vorgaben
- Die beiden langen `switch` zu **einer** Funktion zusammenfassen, die je Nummer Feld, Grenzen und Meldung kennt; der neue Wert kommt als Differenz oder absolut.
- Kanäle in `sh.rc_data` mit `get`, fehlende Kanäle gelten als 0. `rc_us_to_norm` und `mode_step_to_norm` aus `bf_flight::shared`.
- Bereich aktiv: wie `isRangeActive`; `IS_RANGE_USABLE` heisst `startStep < endStep`. Grenze 0 oder 48 gilt als offen.
- `C-FIX(F-061)`: Zeilen mit `adjustmentConfig == 0` oder grösser als 33 überspringen. C liest dort vor der Tabelle.
- `C-FIX(F-062)`: Bei HORIZON_STRENGTH ist die Zahl der Töne `|neu - alt| / 8 + 1`.
- Mitte und erster Wert von SIMPLIFIED_MASTER_MULTIPLIER sind Felder, Startwerte 0 und 100. `apply_pids` aus `bf_config::simplified`.
- `f32` nach `int` schneidet ab. Position ist `u8`.
- Schrittweise läuft auch ohne Empfang (nur die Fristen), stufenlos nur mit Empfang (`sh.rx_receiving`).
- Zeiten sind `u32` in ms, Vergleich mit `wrapping_sub(…) as i32`.

## Tests
`crates/bf-oracle-fc/tests/modules.rs` zeigt, wie der C-Code läuft (`Fc::full()`); `processRcAdjustments` bekommt `currentControlRateProfile`.
- alle Funktionen 1 bis 33, schrittweise (`adjustmentCenter` 0) und mit Mittelwert, einzeln und zu dritt gemischt, auch zwei Zeilen am selben Kanal
- je Aufbau 400 Durchgänge im Abstand von 5 bis 700 ms; Kanäle springen zwischen -1, 0 und 1 oder laufen stufenlos, manchmal unverändert; Empfang fällt aus
- nach jedem Durchgang gleich: PG 14 und das aktive Profil der Drehraten bytegleich, `getAdjustmentsRangeName`, `getAdjustmentsRangeValue`
- Host im Test: Profilwechsel über `getCurrentControlRateProfileIndex` und `getCurrentBatteryProfileIndex` vergleichen. Wechselt das Profil der Drehraten, danach mit dem neuen weiterrechnen, wie in C beim nächsten Aufruf
- Zahl der Töne über `beeper.c:beep_multiBeeps` (65 Bytes: je Ton 2, dazwischen 20, Ende 255); vor jedem Durchgang `beeperSilence` rufen und das erste Byte auf 255 setzen. Fallende Werte von HORIZON_STRENGTH ausnehmen und selbst prüfen (F-062)
- eigener Test: Zeile mit Funktion 0 und sonst gültigem Bereich ändert nichts (F-061)

## Nicht im Umfang
- Zeile im Flugschreiber, Speichern der Konfiguration, CLI-Befehl `adjrange`

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-core --all-targets -- -D warnings` ohne Meldung
