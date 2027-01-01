+++
id = "T-1210"
title = "Pieper"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-BEEP-001"]
targets = []
paths = ["crates/bf-io/src/beeper.rs", "crates/bf-io/tests/beeper.rs"]
context = [
  "ref/betaflight/src/main/io/beeper.h:29-32",
  "ref/betaflight/src/main/io/beeper.h:37-64",
  "ref/betaflight/src/main/io/beeper.h:100-104",
  "ref/betaflight/src/main/drivers/system.h:55-59",
  "ref/betaflight/src/main/io/beeper.c:97-109",
  "ref/betaflight/src/main/io/beeper.c:194-213",
  "ref/betaflight/src/main/io/beeper.c:252-552",
  "crates/bf-config/src/gen_tables.rs:20-20",
  "crates/bf-config/src/gen_tables.rs:260-285",
  "crates/bf-io/src/data.rs:47-57",
  "crates/bf-io/src/data.rs:221-277",
  "crates/bf-oracle-fc/tests/modules.rs:24-47",
  "crates/bf-io/tests/common/mod.rs:73-135",
]

[[test]]
id = "T-1210-1"
level = "host"
command = 'cargo test -p bf-io --test beeper'
measure = 'Ein, Aus, Warnleuchte und ESC-Signal gegen C'
expect = 'gleich'
verifies = ["REQ-BEEP-001"]
+++

# Pieper

## Ziel
Tonfolgen des Piepers, Vorrang der Meldungen und das Rufsignal über die Motoren.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Lage der übrigen Firmware, die nicht in `FlightData` steht
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BeeperState {
    pub usb_active: bool,             // C: usbCableIsActive
    pub configurator_active: bool,    // C: mspSerialIsConfiguratorActive
    pub motors_running: bool,         // C: areMotorsRunning
    pub failsafe_monitoring: bool,    // C: failsafeIsMonitoring
    pub failsafe_receiving: bool,     // C: failsafeIsReceivingRxData
    pub trying_to_arm: bool,          // C: isTryingToArm
    pub last_disarm_us: u32,          // C: getLastDisarmTimeUs
}
/// Was ein Durchgang auslöst
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BeeperOutput {
    pub dshot_beacon: bool,           // C: dshotCommandWrite(ALL_MOTORS, …, dshotBeaconTone, …)
    pub visual_beep: bool,            // C: osdSetVisualBeeperState(true)
}
pub struct Beeper { … }
impl Beeper {
    pub const fn new() -> Self;
    /// `mode` wie `beeperMode_e`. C: beeper
    pub fn play(&mut self, mode: u8, cfg: &BeeperConfig, d: &FlightData, st: &BeeperState);
    pub fn silence(&mut self);
    pub fn confirmation(&mut self, count: u8, cfg: &BeeperConfig, d: &FlightData, st: &BeeperState);
    pub fn warning(&mut self, count: u8, cfg: &BeeperConfig, d: &FlightData, st: &BeeperState);
    pub fn update(&mut self, now_us: u32, cfg: &BeeperConfig, d: &FlightData, st: &BeeperState) -> BeeperOutput;
    pub fn is_on(&self) -> bool;                // C: beeperIsOn
    pub fn warning_led(&self) -> bool;          // zuletzt warningLedEnable (true) oder …Disable (false)
    pub fn arming_beep_us(&self) -> u32;        // C: getArmingBeepTimeMicros
}
```

## Vorgaben
- Tonfolgen aus `BEEPER_TABLE`. Einträge ohne Folge (`sequence` leer) übergeht `play` wie C bei `NULL`.
- `GPS_STATUS` (9) und `MULTI_BEEPS` (14) spielen den veränderlichen Puffer mit 65 Bytes, nicht die Tabelle.
- `C-COMPAT`: Während des Abspielens darf der Puffer überschrieben werden, `beeperGpsStatus` tut das bei jedem Durchgang. Die Position bleibt dabei stehen.
- Nie hinter den Puffer lesen: Fehlt dort das Ende, gilt das wie `BeepError`.
- `play` mit laufendem Eintrag: nur ein echt höherer Vorrang (kleinere Zahl) unterbricht.
- Alle Zeiten sind `u32` und laufen über: vergleichen mit `wrapping_sub(…) as i32`. `beeperNextToggleTime == 0` heisst „sofort".
- Der Zeitstempel des letzten Rufsignals wird auch ohne Ton nachgeführt (`BEACON_MAX_AGE_US`), Startwert 0.
- `visual_beep` ist nur beim Übergang wahr. Der Vergleichswert (`visualWasOn`) ändert sich nur in Durchgängen, die bis zum Ende laufen.
- `getBatteryState() == BATTERY_NOT_PRESENT` ist `d.battery.state == 3`; `STATE(GPS_FIX)` ist `state_flag::GPS_FIX`; FEATURE_GPS ist Bit 7 in `features`.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-oracle-fc/tests/modules.rs` zeigt, wie der C-Code läuft. Flugzustand mit `common::apply` übertragen.
- C-Seite: `Fc::full()`, `beeperSilence` nach dem Start; Zustand lesen über `beeper.c:beeperIsOn`, `beeper.c:armingBeepTimeMicros`, `beeper.c:lastDshotBeaconCommandTimeUs`, `beeper.c:beeperPos`
- In der Vergleichsbibliothek sind USB, Konfigurator und Motoren immer aus und das Failsafe wird nicht überwacht (`failsafe_monitoring`, `failsafe_receiving`: mit `failsafeIsMonitoring()` und `failsafeIsReceivingRxData()` abfragen und übernehmen). `trying_to_arm` ebenso über `isTryingToArm()`.
- jede der 23 Meldungen einzeln bis zum Ende, Schritt 1 ms: Verlauf von `is_on` gleich
- 200 Abläufe mit je 3000 Durchgängen im Abstand von 1 bis 15 ms: zufällig `beeper`, `beeperSilence`, `beeperConfirmationBeeps` und `beeperWarningBeeps` (0 bis 40), Schalter BEEPER_ON, BEEP_GPS_COUNT und BEEPER_MUTE, Akkuzustand 0 bis 4, Satelliten 0 bis 40 mit und ohne Fix, `beeper_off_flags` und `dshotBeaconOffFlags` zufällig
- ein Teil der Abläufe beginnt kurz vor dem Überlauf der Zeit (`0xFFFF_0000`)
- ESC-Signal: `dshot_beacon` genau dann, wenn sich `lastDshotBeaconCommandTimeUs` auf die aktuelle Zeit ändert
- eigene Tests ohne C für `usb_active`, `configurator_active`, `motors_running`, `failsafe_monitoring` und `visual_beep`

## Nicht im Umfang
- Ausgabe am Pin, PWM-Ton, Warnleuchte und DShot-Befehl, `systemBeep`
- Änderungen an `data.rs` und `common/mod.rs`. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
