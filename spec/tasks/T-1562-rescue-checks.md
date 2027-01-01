+++
id = "T-1562"
title = "GPS Rescue: Überwachung und Abbruch"
status = "done"
layer = "core"
depends = ["T-1560"]
requirements = ["REQ-NAV-002"]
targets = []
paths = ["crates/bf-nav/src/rescue_checks.rs", "crates/bf-nav/tests/rescue_checks.rs"]
context = [
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:156-160",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:261-267",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:269-281",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:283-291",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:293-486",
  "ref/betaflight/src/main/flight/gps_rescue_multirotor.c:126-128",
  "ref/betaflight/src/main/flight/autopilot_multirotor.c:1535-1538",
  "crates/bf-config/src/gen_pg.rs:1879-1893",
  "crates/bf-nav/src/rescue_state.rs:1-400~",
  "crates/bf-nav/tests/common/mod.rs:321-343",
  "crates/bf-nav/tests/common/mod.rs:346-351",
  "crates/bf-nav/tests/common/mod.rs:353-371",
  "crates/bf-nav/tests/common/mod.rs:375-388",
  "crates/bf-nav/tests/common/mod.rs:397-411",
  "crates/bf-nav/tests/common/mod.rs:416-431",
  "crates/bf-nav/tests/common/mod.rs:444-447",
  "crates/bf-nav/tests/common/mod.rs:452-459",
  "crates/bf-nav/tests/common/mod.rs:463-475",
  "crates/bf-nav/tests/common/mod.rs:479-494",
  "crates/bf-nav/tests/common/mod.rs:501-506",
]

[[test]]
id = "T-1562-1"
level = "host"
command = 'cargo test -p bf-nav --test rescue_checks'
measure = 'Phase, Fehler, Zähler und Entschärfen gegen gps_rescue_multirotor.c über 400 Folgen zu 6000 Durchläufen'
expect = 'gleich nach jedem Durchlauf'
verifies = ["REQ-NAV-002"]
+++

# GPS Rescue: Überwachung und Abbruch

## Ziel
Die Überwachung, die GPS Rescue abbricht, in den Notabstieg wechselt oder nach der Landung entschärft.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `USE_FLIGHT_PLAN` und `USE_WING` sind auf allen Boards aus, `USE_GPS`, `USE_BARO`, `USE_RANGEFINDER`, `USE_OPTICALFLOW`, `USE_POSITION_HOLD` sind an.

`ENABLE_RESCUE_PLAN` ist auf allen Boards 0: Es gilt der eigene Regler in `gps_rescue_multirotor.c`, nicht der Flugplan.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug)] pub struct Checks { … }
impl Checks {
    pub fn new() -> Self;
    /// C: performSanityChecks
    pub fn run(&mut self, r: &mut Rescue, inp: &RescueInputs, pos: &mut PositionControl);
}
```

## Vorgaben
- Jeder Vergleich mit C ist bitgleich (`common::assert_bits`). Darum Reihenfolge und Klammern der Rechnung genau wie in C, `f32` überall, `libm::` für `sqrtf`, `fabsf`, `sinf`, `cosf`, `fmodf`, `atan2f`.
- `DEBUG_SET` entfällt. Zeitvergleiche: `a.wrapping_sub(b) as i32` (C `cmpTimeUs`).
- Die Variablen in der C-Funktion behalten ihren Wert über das Ende einer Rettung hinaus. `oneSecondPassed` beginnt mit `true`, `lastSanityCheck` mit 0.
- Der Sekundentakt läuft **vor** der Abfrage auf `Idle` weiter, wie in C.
- `rescueDisarmNow` setzt hier `r.disarm = true`, Phase `Idle` und die Zähler. `setArmingDisabled(ARMING_DISABLED_ARM_SWITCH)` und `disarm(DISARM_REASON_FAILSAFE)` macht der Aufrufer.
- Nach einem Absturz (`crash_recovery`) läuft die Funktion weiter und kann noch zählen. Steht schon ein Fehler an, folgt auf das Entschärfen sogar noch der Wechsel nach `EmergDescent` (`// C-COMPAT(F-096)`, Test `rescue_in_c_can_disarm`). `r.disarm` bleibt dabei gesetzt. Nur an zwei Stellen kehrt die Funktion bei `Idle` zurück.
- Wechselt der Notabstieg die Phase, gilt in derselben Sekunde schon der Zweig der neuen Phase.
- `sanityChecks`: 0 = aus, 1 = an, 2 = nur im Failsafe. `hardFailsafe` ist `!sh.rx_receiving`.
- Zähler sind `i8`; `MAX(0, x)`. Rechnen mit `wrapping_add`.
- `measured / target` darf durch 0 nie teilen (eigener Zweig bei genau 0). NaN und unendlich wie in C behandeln: `a > 0.5` ist bei NaN falsch.
- `getAltitudeCm()` ist `inp.filtered_altitude_cm`, nicht die Höhe aus `Sensor`.

## Tests
C: `fc.func::<extern "C" fn()>("gps_rescue_multirotor.c:performSanityChecks")`. Vor jedem Aufruf Zeit, Eingaben und Zielwerte in beiden Welten gleich setzen (`fc.write("rescueState", …)`, `position.c:altitudeCm` für `getAltitudeCm`, prüfen mit `fc.func`). Der Test wechselt die Phasen selbst zufällig.
- 400 Folgen zu 6000 Durchläufen; damit Zeitgrenzen erreicht werden, je Durchlauf 10 ms bis 1,2 s
- Jede Grenze einzeln, eine Sekunde davor und genau erreicht: 10 s ohne Steigen, 15 s Nase vorn, 10 s Drehen (nahe und fern vom Start), 20 s kein Fortschritt, 15 s wenig Satelliten, 15 s Nichtstun, 15 s im Abstieg zu langsam, 15 s am Boden
- `sanityChecks` 0 bis 3 mit und ohne Empfang, mit und ohne gültige Höhe
- Start näher als 5 m unter der Landehöhe, ohne Startpunkt, Absturz in jeder Phase
- Zeit läuft über 2^32 µs
- Nach dem Entschärfen ist in C `armingFlags` gelöscht: vor dem nächsten Durchlauf wieder setzen

## Nicht im Umfang
- Wechsel der Phasen im Normalablauf (T-1564)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-nav --all-targets -- -D warnings` ohne Meldung
