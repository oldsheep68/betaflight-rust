+++
id = "T-1680"
title = "Motorausgabe: Zuordnung aus der Konfiguration zu Timer und DMA"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-DSHOT-001"]
targets = []
paths = ["crates/bf-fw-stm32/src/motor_setup.rs", "crates/bf-fw-stm32/tests/motor_setup.rs"]
context = [
  "crates/bf-hal-stm32/src/motor.rs",
  "crates/bf-oracle-hw/src/lib.rs:pub",
  "crates/bf-hal-stm32/tests/common/mod.rs:176-243",
  "ref/betaflight/src/platform/common/stm32/dshot_dpwm.c:164-214",
  "ref/betaflight/src/platform/STM32/dshot_bitbang.c:373-420",
  "ref/betaflight/src/platform/STM32/dshot_bitbang.c:100-114",
  "crates/bf-config/src/gen_tables.rs:10-10",
  "crates/bf-cli/src/timer.rs:pub",
]

[[test]]
id = "T-1680-1"
level = "host"
command = 'cargo test -p bf-fw-stm32 --test motor_setup'
measure = 'Alle Pins und Einträge der Timertabelle auf F405 und F411 gegen das C-Original'
expect = 'gleich'
verifies = ["REQ-DSHOT-001"]
+++

# Motorausgabe: Zuordnung aus der Konfiguration zu Timer und DMA

## Ziel
Aus der Betaflight-Konfiguration entsteht ein `bf_hal_stm32::motor::Setup` oder eine Liste `Line` für PWM, Servos und LED-Streifen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. Die Tabellen `TIMER_HW` und `TIMER_DMA` in `crates/bf-config/src/gen_tables.rs` gelten für den F405. `bf-cli` ist nur Vorlage, keine Abhängigkeit: Das Suchen in der Tabelle hier selbst schreiben.

## Schnittstelle
```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family { F405, F411 }
/// Ausgang eines Pins nach timerIOConfig, ohne `motorInversion`. C: timerGetConfiguredByTag, dmaGetChannelSpecByTimer
pub fn line(cfg: &Config, family: Family, sysclk_hz: u32, tag: u8) -> Option<Line>;
/// Motoren in der Reihenfolge von `motorOutputReordering`, mit `motorInversion`. `None`: Ein Pin hat keinen Timer.
pub fn motor_lines(cfg: &Config, family: Family, sysclk_hz: u32, count: usize) -> Option<[Option<Line>; MAX_MOTORS]>;
/// Digitales Protokoll; `busy` sind belegte Ströme nach `Stream::index`. `None`: analog, kein Timer, kein Strom, zwei
/// Motoren am selben Strom oder kein Taktgeber frei. C: dshotPwmDevInit, dshotBitbangDevInit, bbFindPacerTimer
pub fn dshot(cfg: &Config, family: Family, sysclk_hz: u32, count: usize, busy: u16) -> Option<Setup>;
```

## Vorgaben
- F411 hat kein TIM8, TIM12, TIM13, TIM14: Diese Zeilen der Tabelle vor dem Abzählen von `index` überspringen.
- Takt des Timers: TIM1, 8, 9, 10, 11 immer `sysclk_hz`. Die übrigen auf F405 `sysclk_hz / 2`, auf F411 `sysclk_hz`.
- Strom des Überlaufs (Controller, Strom, Kanal): TIM1 (2,5,6), TIM2 (1,7,3), TIM3 (1,2,5), TIM4 (1,6,2), TIM5 (1,0,6), TIM8 (2,1,7), sonst keiner.
- `tag` ist `(Port + 1) << 4 | Pin`.
- Betriebsart auf F4: `Mode::Port`, wenn `dev_useDshotBitbang` ON (1) oder AUTO (2) mit Telemetrie ist und das Protokoll nicht Proshot; sonst `Burst`, wenn `dev_useBurstDshot` ON (1) oder AUTO (2) ohne Telemetrie; sonst `Channels`. Die Zahlen in `ref/betaflight/src/main/drivers/dshot_bitbang.h` und `pg/motor.h` nachsehen, ebenso `isDshotBitbangActive` in `src/main/drivers/motor.c`.
- Burst zusammen mit Telemetrie (ON eingestellt): `Channels` nehmen, der Treiber kann beides zugleich nicht.
- Taktgeber in der Reihenfolge von `bbTimerHardware`, Ströme dazu aus `TIMER_DMA`; ein Timer entfällt, wenn ihn ein Motor nicht nur als Pin, sondern ein anderer Nutzer belegt: hier genügt `busy`. `dev_useDshotBitbangedTimer` 1 und 2 beschränken auf TIM1 und TIM8.
- Ströme von zwei Motoren dürfen beim Burst gleich sein, wenn es derselbe Timer ist. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`#[path = "../../bf-hal-stm32/tests/common/mod.rs"] mod common; use common::*;` `line(&hw, tag)` dort ist die Sicht von C; die eigene Funktion mit vollem Namen aufrufen.
- Jede Zeile von `TIMER_HW`, F405 und F411, jeder `index` 1 bis 3 und `dmaopt` -1 bis 2: `timerIOConfig` mit einem Eintrag, Ergebnis gleich C; `None`, wo `hw.timer(tag)` `None` ist
- `dshot` für beide Chips, die drei Betriebsarten und alle vier Protokolle gleich `common::setup(…)`
- Umgekehrte Reihenfolge der Motoren (`dev_motorOutputReordering`) und `dev_motorInversion`
- `busy` mit dem ersten Strom des Taktgebers belegt: Der nächste freie wird genommen, in C mit `hw.claim_dma` derselbe
- Zwei Motoren am selben Strom, Motor ohne Pin, analoges Protokoll: `None`

## Nicht im Umfang
- Einrichten der Hardware, Prüfen der erlaubten Pins

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-fw-stm32 --all-targets -- -D warnings` ohne Meldung
