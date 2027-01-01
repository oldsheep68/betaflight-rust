+++
id = "T-1750"
title = "F405/F411: Flugregler läuft in der Firmware mit, Motoren gesperrt"
status = "done"
layer = "app"
depends = ["T-1730", "T-1712", "T-1440", "T-640"]
requirements = ["REQ-SAFE-001"]
targets = []
paths = ["crates/bf-fw-stm32/src/fc_hw.rs", "crates/bf-fw-stm32/src/fc_wiring.rs", "crates/bf-fw-stm32/src/run.rs", "crates/bf-fw-stm32/src/lib.rs", "crates/bf-fw-stm32/src/gyro_hw.rs", "crates/bf-fw-stm32/src/sensors.rs", "crates/bf-fw-stm32/tests/fc_wiring.rs", "crates/bf-core/src/app.rs", "crates/bf-core/src/commands.rs", "crates/bf-core/tests/fc_command.rs"]
context = [
  "crates/bf-core/src/fc.rs:60-125",
  "crates/bf-core/src/fc.rs:pub",
  "crates/bf-core/src/sched/run.rs:36-90",
  "crates/bf-core/src/sched/mod.rs:pub",
  "crates/bf-fw-stm32/src/gyro_hw.rs:pub",
  "crates/bf-fw-stm32/src/uart_hw.rs:pub",
  "crates/bf-fw-stm32/src/uart.rs:pub",
  "crates/bf-rx/src/frame.rs:40-57",
  "crates/bf-rx/src/receiver.rs:pub",
]

[[test]]
id = "T-1750-1"
level = "host"
command = 'cargo test -p bf-fw-stm32 --test fc_wiring && cargo test -p bf-core --features pilot-diag --test fc_command'
measure = 'Wahl der Empfänger-Schnittstelle und ihrer Einstellungen, Gyro-Takt für den Scheduler, Befehl fc_stats'
expect = 'alle bestanden'
verifies = ["REQ-SAFE-001"]

[[test]]
id = "T-1750-2"
level = "host"
command = 'CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p bf-fw-stm32 --features stm32f405,pilot-diag --target thumbv7em-none-eabihf -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p bf-fw-stm32 --features stm32f411 --target thumbv7em-none-eabihf -- -D warnings && cargo xtask build --board STM32F405 --features pilot-diag --out dist/f405_diag.hex --report-size && cargo xtask check-layout --board STM32F405 --hex dist/f405_diag.hex && CARGO_TARGET_DIR=$PWD/target/fw cargo build -q --release -p fw-f411 --target thumbv7em-none-eabihf && cargo xtask check-gpio'
measure = 'Meldungen, Grösse und Speicherplan, beide Firmwares'
expect = 'Exitcode 0'
+++

# F405/F411: Flugregler läuft in der Firmware mit, Motoren gesperrt

## Ziel
Auf dem Board laufen Gyro, Filter, Regler, Mischer, Empfänger, Lage und Failsafe unter dem Scheduler mit echter Rate. Die App zeigt Lage, Knüppel und Motorwerte. Kein Motorpin wird angesteuert: Die Werte des Reglers enden in einer Variablen.

## Kontext
`bf_core::fc::Fc<H>` (T-1730) verbindet alles und ist am PC geprüft. `run.rs` ruft bisher in einer einfachen Schleife `GyroHw::poll`, `Sensors::on_frame` und `run_once` auf. Ab jetzt treibt `Scheduler::step` mit `Fc` diese Arbeit; `run_once` (USB, MSP, Befehlszeile) läuft im Task SERIAL über `FcHw::serial`. `run.rs` und `sensors.rs` selbst ganz lesen.

## Schnittstelle
```rust
// fc_wiring.rs, am PC testbar
/// Schnittstelle (1..=6) und Einstellung des seriellen Empfängers aus serialConfig und rxConfig
pub fn receiver_port(cfg: &Config) -> Option<(u8, Options)>;
/// Umrechnung der Gyro-Statistik in das, was der Scheduler braucht
pub fn gyro_sync(/* Zahlen aus GyroHw */) -> GyroSync;

// fc_hw.rs, nur auf dem Chip
pub struct Board { /* Gyro, Empfänger, App, Port, USB, Speicher, letzte Motorwerte */ }
impl FcHw for Board { … }
```
Der Befehl `fc_stats` (nur `pilot-diag`, wie `gyro_stats` gebaut) druckt: Systemlast in Prozent, je Task Name, Läufe, mittlere und längste Dauer in µs, dann Scharf-Flag, Arming-Sperren als Hexzahl und die vier Motorwerte des Reglers. Die Daten legt die Hauptschleife in `App` ab.

## Vorgaben
- **`FcHw::motors` speichert nur.** `motor_hw` wird aus `fc_hw.rs` nicht aufgerufen; nur der bestehende Befehl `motor_test` darf Motorpins ansteuern und bleibt unverändert.
- Fehlt der Gyro, läuft die bisherige Schleife mit USB, damit App und Befehlszeile erreichbar bleiben. Der Startablauf vor dem Gyro (Notbremse, USB, Bootloader) bleibt unverändert.
- `Gyro` und `Acceleration` entstehen wie in `Sensors::new`; die Kalibrierung startet dort. Kein zweiter Aufbau derselben Filter: `Sensors` so umbauen, dass beide Wege denselben Code benutzen.
- `sample()` liefert nur neue Messwerte von `GyroHw::poll`; `acc` nur so oft, wie `acc_divisor` vorgibt.
- `now_ms` kommt von `Stm32Clock.millis()`, `micros` von `Stm32Clock.micros()`.
- Nur der Task SERIAL redet mit USB. `app.flight` wird dort mit der übergebenen Momentaufnahme gefüllt. `app.status` bekommt Zykluszeit und Systemlast wie in C (`msp.c`, `MSP_STATUS`).
- Neustart und Bootloader-Anforderung aus `run_once` führt die Hauptschleife nach dem Schritt aus, nicht der Task.
- Akku, Barometer, Analogwandler, Flash-Test und LED laufen wie bisher nach jedem Schritt; keiner davon wartet blockierend.
- `Fc` ist gross. Es liegt statisch im SRAM (wie die Puffer in `motor_hw.rs`), nicht auf dem Stapel; DMA-Puffer bleiben im SRAM.
- `Fc` hält eine Kopie der Konfiguration vom Start. Änderungen wirken wie bisher nach dem Speichern mit Neustart; das im Kommentar festhalten.
- Empfänger-Bytes mit ihrer Eintreffzeit aus `UartHw::read_timed`. Zahl der Datenbits, Parität, Stoppbits und Umkehrung aus `SerialSettings` des Protokolls; `serialrx_inverted` und Eindraht wie `rx.c`/das jeweilige Protokoll in C.
- no_std, kein `unwrap`. Neues `unsafe` nur für den statischen Platz, mit `SAFETY`-Kommentar.

## Tests
- `receiver_port`: ohne RX_SERIAL keine; CRSF, SBUS (umgekehrt, 8E2) und IBUS je mit den Zahlen aus den C-Dateien; zwei Schnittstellen mit RX_SERIAL: die erste wie in C; Schnittstelle, die der Chip nicht hat: keine; Eindraht und `serialrx_inverted` an und aus
- `gyro_sync`: mit und ohne Interrupt
- `fc_stats`: Ausgabe mit vorgegebenen Zahlen Zeichen für Zeichen; ohne Gyro eine Zeile `fc = off`

## Nicht im Umfang
- Motorausgabe, Telemetrie, OSD, Blackbox, GPS, SPI-Empfänger
- Messung auf dem Board (eigener Auftrag)

## Fertig wenn
- Beide Tests bestanden, `cargo fmt` gelaufen
- Im Bericht: Flash- und RAM-Verbrauch vorher und nachher
