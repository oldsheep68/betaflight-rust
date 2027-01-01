+++
id = "T-945"
title = "DShot: Befehle an die Regler"
status = "done"
layer = "driver"
depends = ["T-940"]
requirements = ["REQ-MOT-003"]
targets = []
paths = ["crates/bf-drivers/src/dshot_command.rs", "crates/bf-drivers/tests/dshot_command.rs"]
context = [
  "spec/oracle-fc.md",
  "ref/betaflight/src/main/drivers/dshot_command.c:36-60",
  "ref/betaflight/src/main/drivers/dshot_command.c:72-225",
  "ref/betaflight/src/main/drivers/dshot_command.c:278-358",
  "ref/betaflight/src/main/drivers/dshot_command.h:33-76",
]

[[test]]
id = "T-945-1"
level = "host"
command = 'cargo test -p bf-drivers --test dshot_command'
measure = 'Folge der Ausgaben je Takt für alle Befehle, 1 bis 4 in der Warteschlange, drei Zykluszeiten gegen C'
expect = 'gleich'
verifies = ["REQ-MOT-003"]
+++

# DShot: Befehle an die Regler

## Ziel
Befehle wie Drehrichtung oder Piepton werden zwischen die normalen Motorwerte eingefügt, mit den vorgeschriebenen Pausen und Wiederholungen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub const ALL_MOTORS: u8 = 255;
pub struct CommandQueue { … }
impl CommandQueue {
    pub fn new(pid_loop_us: u32) -> Self;
    /// `enabled` = dshotStreamingCommandsAreEnabled; `false`: nicht angenommen
    pub fn write(&mut self, motor: u8, motor_count: usize, command: u8, enabled: bool, motors_idle: bool) -> bool;
    pub fn is_empty(&self) -> bool;
    pub fn is_processing(&self) -> bool;
    pub fn current(&self, motor: usize) -> u8;
    /// je Ausgabetakt: `true` = jetzt senden, `false` = Takt auslassen
    pub fn output_enabled(&mut self, motors_idle: bool) -> bool;
}
/// Bereitschaft nach dem Einschalten der Motorausgabe (3 s), bleibt danach erfüllt
#[derive(Default)] pub struct StreamingReady { … }
impl StreamingReady { pub fn check(&mut self, now_ms: u32, enabled_at_ms: u32, motors_enabled: bool) -> bool; }
```

## Vorgaben
- Nur Einfügen im laufenden Betrieb (`DSHOT_CMD_TYPE_INLINE`). Blockierende Befehle folgen mit dem Hardwareteil.
- Nachlauf immer 1 ms, auch bei Pieptönen: `// C-COMPAT(F-016)`.
- Warteschlange mit vier Plätzen, davon drei nutzbar. `command` höchstens 47.
- `output_enabled` ruft C nur auf, wenn die Warteschlange nicht leer ist. In Rust: leere Warteschlange liefert `true` und ändert nichts.
- `repeats` ist `u8` und wird vor dem Test verringert.
- `motor_count` über 8 begrenzen.
- C-Seite: `dshotCommandWrite(u8 index, u8 count, u8 command, u8 type = 0)`, `dshotCommandOutputIsEnabled(u32) -> bool`, `dshotCommandGetCurrent(u32) -> u8`, `dshotCommandQueueEmpty() -> bool`, `dshotCommandIsProcessing() -> bool`, `dshotSetPidLoopTime(u32)`. Vorher Konfiguration mit `dev_motorProtocol = 6` und `fc.set_time(5_000_000)`.
- Im Orakel gelten die Motoren nie als ruhend: Der Befehl bleibt bei IDLEWAIT. Für den Vergleich beide Seiten mit `motors_idle = false` schreiben und danach in C den Platz von Hand weiterschalten: Eintrag 24 Byte in `commandQueue` (`state` bei 0, `u32` Zähler bei 4, Nachlauf bei 8, Wiederholungen bei 12, Befehle ab 13): Zustand 1 und Zähler `10000 / pid_loop_us` aufgerundet; in Rust im selben Takt `motors_idle = true`.
- Zykluszeiten 125, 250, 312 µs.

## Nicht im Umfang
- Blockierende Befehle, Weitergabe an die Hardware

## Fertig wenn
- Alle Tests bestanden
