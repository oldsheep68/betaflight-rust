+++
id = "T-1712"
title = "Motorausgabe in die F405- und F411-Firmware einbauen"
status = "done"
layer = "app"
depends = ["T-1710"]
requirements = ["REQ-SAFE-001", "REQ-MOT-002"]
targets = []
paths = [
  "crates/bf-fw-stm32/src/motor_hw.rs", "crates/bf-fw-stm32/src/lib.rs", "crates/bf-fw-stm32/src/run.rs",
  "crates/bf-fw-stm32/src/motor_test.rs", "crates/bf-fw-stm32/tests/motor_test.rs",
  "crates/bf-core/src/app.rs", "crates/bf-core/src/commands.rs", "crates/bf-core/tests/motor_command.rs",
  "firmware/f405/src/main.rs", "firmware/f411/src/main.rs",
]
context = [
  "crates/bf-fw-stm32/src/run.rs:68-155",
  "crates/bf-fw-stm32/src/motor_setup.rs:pub",
  "crates/bf-hal-stm32/src/motor.rs:pub",
  "crates/bf-core/src/commands.rs:pub",
  "firmware/f405/src/main.rs",
  "firmware/f411/src/main.rs",
  "ref/betaflight/src/main/msp/msp.c:3368-3375",
  "ref/betaflight/src/main/drivers/nvic.h:28-34",
]

[[test]]
id = "T-1712-1"
level = "host"
command = 'cargo test -p bf-fw-stm32 --test motor_test && cargo test -p bf-core --test motor_command && cargo test -p bf-core --features pilot-diag --test motor_command'
measure = 'Freigabe, Zeitgrenze und Ablehnung'
expect = 'alle bestanden'
verifies = ["REQ-MOT-002"]

[[test]]
id = "T-1712-2"
level = "host"
command = 'CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p bf-fw-stm32 --features stm32f405,pilot-diag --target thumbv7em-none-eabihf -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p bf-fw-stm32 --features stm32f411 --target thumbv7em-none-eabihf -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo build -q --release -p fw-f405 --target thumbv7em-none-eabihf && CARGO_TARGET_DIR=$PWD/target/fw cargo build -q --release -p fw-f411 --target thumbv7em-none-eabihf'
measure = 'Übersetzen für beide Chips'
expect = 'ohne Meldung'
verifies = ["REQ-SAFE-001"]
+++

# Motorausgabe in die F405- und F411-Firmware einbauen

## Ziel
Die Pilotfirmware kann Motorausgänge mit DShot ansteuern, aber nur nach einer ausdrücklichen, kurzlebigen Freigabe über die Befehlszeile. Ohne Freigabe bleiben die Motorpins Eingänge wie bisher (REQ-SAFE-001). Der Flugregler wird hier noch nicht eingebaut.

## Kontext
`MotorOut` (T-1710) rechnet und bedient den Treiber. `firmware/f411/examples/dshot_test.rs` zeigt, wie Treiber, Puffer und Interrupts am Chip zusammenkommen (`Mutex<RefCell<Option<…>>>`, `singleton!`, Freigabe im NVIC); das ist an der Hardware geprüft. Neue Befehle der Befehlszeile mit `pilot-diag` stehen in `commands.rs` (Beispiele `flash_test`, `uart_test`), ihre Tests in `crates/bf-core/tests`.

## Schnittstelle
`motor_test.rs`, reine Logik ohne Chip, am PC testbar:
```rust
/// Freigabe eines Motortests: höchstens `MAX_VALUE`, höchstens `MAX_MS` seit dem letzten Befehl.
pub const MAX_VALUE: u16 = 200;   // DShot-Wert, 48 ist der kleinste Lauf
pub const MAX_MS: u32 = 2000;
pub struct MotorTest { /* … */ }
impl MotorTest {
    pub fn new() -> Self;                                   // gesperrt
    pub fn start(&mut self, motor: u8, value: u16, now_ms: u32) -> bool; // false: abgelehnt, bleibt oder wird gesperrt
    pub fn stop(&mut self);
    /// Werte dieses Takts; nach Ablauf dauerhaft 0, bis `start` neu kommt
    pub fn values(&mut self, now_ms: u32) -> [f32; 8];
    pub fn active(&self) -> bool;
}
```
`motor_hw.rs` (nur `stm32f4`):
```rust
/// Richtet Ausgabe, Puffer und Interrupts ein. false: Protokoll ist nicht DShot, Aufteilung unmöglich oder schon eingerichtet.
pub fn init(cfg: &Config, sysclk_hz: u32, count: usize, busy: u16) -> bool;
pub fn write(values: &[f32; 8]);          // wartet höchstens so lange, wie `MotorOut::ready` verlangt
pub fn disable();
pub fn on_dma(stream: Stream);            // aus den Interrupts
```

## Vorgaben
- Befehl `motor_test <motor 1-4> <wert>` und `motor_test stop`, nur mit `pilot-diag`, legt den Auftrag in `App` ab wie `flash_test`. Erst der erste gültige Auftrag ruft `motor_hw::init`; vorher wird kein Motorpin angefasst.
- Nach `init` sendet die Hauptschleife alle 1000 µs einen Takt, Zeitvergleich mit `wrapping_sub`. Kommt 2 s kein neuer Befehl, sendet sie weiter Wert 0. Vor `Reboot`, `BootloaderRom` und in `on_crash` `motor_hw::disable()` beziehungsweise bei einem Absturz sofort neu starten wie bisher.
- `busy`: Bitmaske der schon benutzten DMA-Ströme, Bit = `Stream::index()`. Gyro an SPI1: DMA2 Strom 2 und 3, dazu der Strom des ADC, wenn er läuft. Verlangt ein Motor einen belegten Strom, liefert `init` false; auch für Timer und Burst, wo `motor_setup::dshot` das selbst nicht prüft (in `motor_hw::init` nachprüfen).
- Interrupts: Der Gyro benutzt schon `DMA2_STREAM2`. Diesen Handler nicht verändern, ausser dass ein Motorstrom dort nie landet, weil er belegt ist. Alle übrigen Ströme von DMA1 und DMA2, die Motoren treffen können (`motor_setup`, `TIMER_DMA`), bekommen in beiden `main.rs` einen Handler, der `motor_hw::on_dma` ruft. Ein Handler für einen Strom, der schon einen Handler hat, wird nicht doppelt angelegt.
- Vorrang im NVIC wie C `NVIC_PRIO_DSHOT_DMA` = (2, 1), umgerechnet wie in `uart_hw.rs`. Der Gyro mit 0 geht vor.
- Der kritische Abschnitt um `write` darf nur den Zugriff umfassen, nicht das Warten auf Antworten.
- Kein `static mut`. Jeder `unsafe`-Block mit `// SAFETY:`.

## Tests
- `motor_test.rs`: gesperrt nach `new`; Wert 47, 201, Motor 0 und 5 abgelehnt und ein laufender Test dabei gestoppt; nur der gewählte Motor hat einen Wert, die übrigen 0; bei 2000 ms noch aktiv, bei 2001 ms 0 und bleibt 0; Ablauf auch über den Überlauf von `now_ms`; ein neuer Befehl verlängert
- `motor_command.rs`: mit `pilot-diag` legt der Befehl den Auftrag ab, falsche Angaben legen keinen ab; ohne `pilot-diag` ist der Befehl unbekannt

## Nicht im Umfang
- Flugregler, Mischer, `MSP_SET_MOTOR`, PWM-Protokolle, Änderungen an `ALLOWED_PINS`
- Flashen: Das macht später eine eigene Hardwareprüfung.

## Fertig wenn
- Alle Tests bestanden, `cargo fmt` gelaufen, beide Firmwares übersetzen ohne Meldung
