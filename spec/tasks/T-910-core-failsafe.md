+++
id = "T-910"
title = "Failsafe-Ablauf"
status = "done"
layer = "core"
depends = ["T-900", "T-905"]
requirements = ["REQ-FS-001"]
targets = []
paths = ["crates/bf-core/src/failsafe.rs", "crates/bf-core/tests/failsafe.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:216-300",
  "crates/bf-flight/src/shared.rs:330-430",
  "crates/bf-config/src/gen_pg.rs:688-698",
  "ref/betaflight/src/main/flight/failsafe.h:25-119",
  "ref/betaflight/src/main/flight/failsafe.c:108-132",
  "ref/betaflight/src/main/flight/failsafe.c:175-238",
  "ref/betaflight/src/main/flight/failsafe.c:245-288",
  "ref/betaflight/src/main/flight/failsafe.c:301-583",
  "crates/bf-core/src/rc_controls.rs:1-20~",
]

[[test]]
id = "T-910-1"
level = "host"
command = 'cargo test -p bf-core --test failsafe'
measure = 'alle Folgen, Vergleich alle 10 ms'
expect = 'alle Zustände gleich C'
verifies = ["REQ-FS-001"]
+++

# Failsafe-Ablauf

## Ziel
Der Ablauf bei Verbindungsverlust: Wartezeit, Landen oder Abschalten, Rückkehr der Verbindung.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq)] #[repr(u8)] pub enum Phase { … }   // failsafePhase_e, gleiche Reihenfolge und Werte
pub struct Failsafe { pub phase: Phase, pub monitoring: bool, pub link_up: bool, pub events: i16, … }
impl Failsafe {
    pub fn new(cfg: &FailsafeConfig) -> Self;                               // failsafeInit + failsafeReset
    pub fn reset(&mut self, cfg: &FailsafeConfig);
    pub fn on_valid_data(&mut self, now_ms: u32, sh: &mut Shared);
    pub fn on_failed_data(&mut self, now_ms: u32, sh: &mut Shared);
    pub fn check_period(&mut self, now_ms: u32, sh: &mut Shared);           // alle 10 ms
    pub fn suspend(&mut self, us: u32);  pub fn resume(&mut self, now_ms: u32);
    /// alle 10 ms. `crash_recovery` = crashRecoveryModeActive(), `configurator` = App verbunden
    pub fn update(&mut self, now_ms: u32, sh: &mut Shared, cfg: &FailsafeConfig, throttle_low: bool, crash_recovery: bool, configurator: bool);
}
```

## Vorgaben
- `sh.failsafe_active` ist `failsafeState.active` und wird nur hier geschrieben. `failsafeReset` setzt es in C **nicht** zurück; so lassen.
- `disarm(FAILSAFE)` ist `sh.disarm(DisarmReason::Failsafe)`; danach `disable::FAILSAFE`.
- `armed` wird am Anfang von `update` gelesen und in der Schleife nicht neu.
- Pieptöne: `sh.beeper` auf die Nummer aus `beeperMode_e` (`BEEPER_RX_LOST` 2, `BEEPER_RX_LOST_LANDING` 3).
- GPS Rescue ist noch nicht portiert: `FAILSAFE_PROCEDURE_GPS_RESCUE` (2) verhält sich wie in C ohne eingerichtete Rettung, also Landen. Die Bedingung `failsafe_procedure != GPS_RESCUE` beim sofortigen Abschalten bleibt trotzdem stehen.
- Flugplan- und Flächenzweige (`ENABLE_FLIGHT_PLAN`, `ENABLE_RESCUE_PLAN`, `USE_WING`) entfallen. Die Phasennummern bleiben gleich wie im F405-Build; welche Phasen dort eingebaut sind, zeigt `failsafe.h`.
- Vergleiche mit `millis() >` sind ohne Überlaufschutz; so übernehmen. `cmp32` mit Vorzeichen.
- Die Schleife `do … while (reprocessState)` muss immer enden: höchstens 8 Durchläufe, Test darauf.
- Tests gegen C: dieselbe Zeit- und Ereignisfolge auf beiden Seiten, alle 10 ms Vergleich von `phase`, `rxLinkState`, `active`, `armingFlags`, `armingDisableFlags`, `flightModeFlags`. C-Struktur `failsafeState_t` siehe `failsafe.h` (`events` bei 0, `monitoring` 2, `active` 3, danach acht `u32`, `phase` bei 36, `rxLinkState` 37, Schalter 38).
- Folgen: Verlust mit Gas oben und unten, kurz und lang, Rückkehr vor und nach Ablauf, Landen bis `failsafe_landing_time` 0 und 2, Schalterarten STAGE1, KILL, STAGE2, Entschärfen während der Landung, drei Verfahren.

## Nicht im Umfang
- Rettung per GPS

## Fertig wenn
- Alle Tests bestanden
