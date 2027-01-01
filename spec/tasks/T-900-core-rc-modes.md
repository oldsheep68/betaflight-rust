+++
id = "T-900"
title = "Betriebsarten aus den Schalterstellungen"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-ARM-001"]
targets = []
paths = ["crates/bf-core/src/rc_modes.rs", "crates/bf-core/tests/rc_modes.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-flight/src/shared.rs:8-60",
  "crates/bf-flight/src/shared.rs:108-200",
  "crates/bf-flight/src/shared.rs:330-430",
  "crates/bf-config/src/gen_pg.rs:654-661",
  "ref/betaflight/src/main/fc/rc_modes.h:85-140",
  "ref/betaflight/src/main/fc/rc_modes.c:50-62",
  "ref/betaflight/src/main/fc/rc_modes.c:104-286",
]

[[test]]
id = "T-900-1"
level = "host"
command = 'cargo test -p bf-core --test rc_modes'
measure = '3000 Zuordnungen mit je 20 Stellungen, dauerhafte Schalter, Entfernen von Zeilen'
expect = 'bitgleich'
verifies = ["REQ-ARM-001"]
+++

# Betriebsarten aus den Schalterstellungen

## Ziel
Die Zuordnung von Schaltern zu Betriebsarten mit UND, ODER und Verknüpfungen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub type Conditions = [ModeActivationConditions; 20];
pub struct Modes { … }                // stickyModesEverDisabled, aktive und verknüpfte Zeilen
impl Modes {
    pub fn new(c: &Conditions) -> Self;
    pub fn analyze(&mut self, c: &Conditions);                         // nach jeder Änderung der Zuordnung
    pub fn update(&mut self, now_us: u32, sh: &mut Shared, c: &Conditions);   // schreibt sh.boxes und sh.airmode
}
pub fn range_active(sh: &Shared, c: &ModeActivationConditions) -> bool;
pub fn is_present(c: &Conditions, id: u8) -> bool;
pub fn is_linked(c: &Conditions, id: u8) -> bool;
pub fn remove(c: &mut Conditions, id: u8);
```

## Vorgaben
- `linkedTo == 0` heisst nicht verknüpft; auf ARM (0) kann man darum nicht verknüpfen.
- `modeId` und `linkedTo` ab 64 oder ab `BOX_COUNT` dürfen keinen Panic auslösen. In C greift `bitArrayGet` dann ausserhalb; hier Zeile überspringen, vom Vergleich ausnehmen.
- `auxChannelIndex + 4` über 17: Bereich nicht aktiv.
- Dauerhafte Schalter: PARALYZE bleibt für immer an; beide müssen nach 5 s Laufzeit (`STICKY_MODE_BOOT_DELAY_US`) einmal aus gewesen sein.
- `sh.airmode` = Feature AIRMODE oder Box AIRMODE.
- `MODE_STEP_TO_NORM` ist `mode_step_to_norm`. Grenzfälle: Anfang 0 und Ende 48 sind offen.
- Die MAVLink-Übersteuerung entfällt.
- Tests gegen C: 3000 zufällige Zuordnungen (Bereiche, UND/ODER, Verknüpfungen, doppelte Zeilen) mit je 20 Kanalstellungen; `fc.set_pg(…)` der Gruppe, dann `analyzeModeActivationConditions`, `rcData` setzen, `updateActivatedModes`, Vergleich `rcModeActivationMask` (`u64`) und `airmodeEnabled`. `removeModeActivationCondition(u8)` gegen die Bytes der Gruppe.

## Nicht im Umfang
- Wirkung der Betriebsarten (T-930)

## Fertig wenn
- Alle Tests bestanden
