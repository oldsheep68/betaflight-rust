+++
id = "T-1812"
title = "Motorwerte aus App und Befehlszeile, Rücksetzen bei USB-Verlust"
status = "done"
layer = "app"
depends = ["T-1806", "T-1750"]
requirements = ["REQ-SAFE-001"]
targets = []
paths = [
  "crates/bf-core/src/motor_override.rs", "crates/bf-core/src/lib.rs", "crates/bf-core/src/app.rs",
  "crates/bf-core/src/port.rs", "crates/bf-core/src/commands.rs", "crates/bf-core/src/fc.rs",
  "crates/bf-core/tests/motor_override.rs",
]
required = ["crates/bf-core/src/motor_override.rs", "crates/bf-core/tests/motor_override.rs"]
context = [
  "ref/betaflight/src/main/msp/msp.c:3367-3374",
  "ref/betaflight/src/main/cli/cli.c:4927-4984",
  "ref/betaflight/src/main/cli/cli.c:9133-9146",
  "ref/betaflight/src/main/fc/tasks.c:135-186",
  "ref/betaflight/src/main/flight/mixer_init.c:297-312",
  "ref/betaflight/src/main/flight/mixer_init.c:503-511",
  "crates/bf-core/src/fc.rs:80-125",
  "crates/bf-core/src/fc.rs:560-582",
  "crates/bf-flight/src/motor_range.rs:pub",
  "crates/bf-core/src/app.rs:232-300",
]

[[test]]
id = "T-1812-1"
level = "host"
command = 'cargo test -p bf-core && cargo test -p bf-core --features pilot-diag'
measure = 'MSP-Rahmen und CLI-Befehle über Port::process, Motorwerte des Mischers über Fc mit einer Testhardware'
expect = 'bestanden'
verifies = ["REQ-SAFE-001"]

[[test]]
id = "T-1812-2"
level = "host"
command = 'cargo clippy -p bf-core --all-targets -- -D warnings && CARGO_TARGET_DIR=target/fw cargo clippy -p bf-fw-stm32 --features stm32f411 --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Meldungen'
expect = 'keine'
+++

# Motorwerte aus App und Befehlszeile

## Ziel
Die Motorregler im Reiter «Motoren» der Betaflight App und der Befehl `motor` setzen die Werte, die der Mischer im unscharfen Zustand ausgibt. Reisst USB ab, gehen sie auf Aus zurück.

## Kontext
`Mixer::motor_disarmed` gibt es schon und wird ausgegeben, niemand schreibt es. `App` (MSP, Befehlszeile) und `Fc` (Mischer) kennen sich nur über `FcHw::serial`. Motorpins steuert die Firmware noch nicht an; das ändert diese Aufgabe nicht.

## Schnittstelle
`crates/bf-core/src/motor_override.rs`:
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotorOverride {
    /// Werte 1000..2000 von aussen; `None`: dieser Motor bleibt, wie er ist
    Set([Option<u16>; 8]),
    /// Alle auf Aus. C: `mixerResetDisarmedMotors`
    Reset,
}
/// C: `checkUsbLinkLost` (tasks.c:143)
#[derive(Default)]
pub struct UsbLink { … }
impl UsbLink { pub fn lost(&mut self, connected: bool) -> bool; }
```
In `App`: `pub motor_override: Option<MotorOverride>`, zu Beginn `None`. In `FcHw` zwei Methoden **mit Vorgabewert**, damit bestehende Umsetzungen unverändert bleiben:
```rust
fn motor_override(&mut self) -> Option<MotorOverride> { None }  // holt ab und leert
fn usb_connected(&self) -> bool { true }
```

## Vorgaben
- `Fc::task_serial` ruft zuerst `hw.serial`, holt dann `motor_override` ab und schreibt `motor_disarmed`; Umrechnung mit den Funktionen aus `bf_flight::motor_range` je nach Protokoll und 3D wie `motorConvertFromExternal`. Nur Motoren unter der Motorzahl setzen, `Reset` setzt alle acht.
- Ist `hw.usb_connected()` falsch, `Set` verwerfen, `Reset` ausführen: Wie in C darf ein noch wartender Befehl die Motoren nach dem Abriss nicht wieder starten.
- Danach `UsbLink::lost(hw.usb_connected())`: Ist es wahr, unscharf und `motors_running`, dann alle auf Aus. C prüft vor MSP; die Reihenfolge hier umgekehrt ist gewollt, damit ein letzter Rahmen den Schutz nicht überschreibt. Als Kommentar festhalten.
- Kommen in einem Durchgang mehrere Aufträge, gilt der letzte je Motor; ein `Reset` löscht alle früheren.
- `MSP_SET_MOTOR`: Weniger Daten als Motorzahl mal 2 → Fehlerantwort, nichts gesetzt. Werte wie in C nicht auf den Bereich prüfen.
- Befehl `motor`: Texte, Prüfungen und Grenzen wie `cliMotor`, `255` für alle. Verlassen der Befehlszeile (auch `exit noreboot`) erzeugt `Reset`.
- Scharf: Die Werte werden gespeichert, aber wie in C erst unscharf ausgegeben.
- `no_std`, kein `unwrap`, `panic`, `Vec`, `format!` in `src/`.

## Tests
- `MSP_SET_MOTOR` mit 4 Motoren, Werte 1000, 1500, 2000 und einer ausserhalb; Ausgabe des Mischers nach dem nächsten Durchgang gegen die Zahlen aus `motorConvertFromExternal`, je für DShot, DShot mit 3D und PWM. Zu kurzer Rahmen, zu langer Rahmen.
- `motor`, `motor 0`, `motor 0 1500`, `motor 255 1200`, `motor 0 999`, `motor 0 2001`, `motor 9 1500`, `motor 0 1 2`: genaue Texte.
- USB: verbunden, Motor läuft, getrennt → nach einem Durchgang alles aus. Nach dem Abriss ein verspätetes `Set` → bleibt aus. Scharf getrennt → bleibt. Zweites Mal getrennt nach neuer Verbindung → wieder aus.
- `exit` und `exit noreboot` nach laufendem Motor → aus.

## Nicht im Umfang
- `fc_hw.rs` in der Firmware, Motorpins, Summer und DShot-Befehle

## Fertig wenn
- Beide Tests bestanden
