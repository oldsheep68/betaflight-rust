+++
id = "T-1692"
title = "Black Pill: Testprogramm für die DShot-Ausgabe"
status = "done"
layer = "board"
depends = ["T-1680", "T-1684", "T-1686"]
requirements = ["REQ-DSHOT-001"]
targets = []
paths = ["firmware/f411/examples/dshot_test.rs"]
context = ["firmware/f411/examples/pin_test.rs", "crates/bf-hal-stm32/src/motor.rs", "crates/bf-hal-stm32/src/dshot_timer.rs:pub", "crates/bf-hal-stm32/src/dshot_port.rs:pub", "crates/bf-fw-stm32/src/motor_setup.rs:pub", "crates/bf-fw-stm32/src/gyro_hw.rs:440-500", "crates/bf-drivers/src/dshot.rs:20-50"]

[[test]]
id = "T-1692-1"
level = "host"
command = 'env CARGO_TARGET_DIR=target/fw cargo clippy -p fw-f411 --example dshot_test --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Übersetzen für den STM32F411'
expect = 'keine Meldung'
verifies = ["REQ-DSHOT-001"]
+++

# Black Pill: Testprogramm für die DShot-Ausgabe

## Ziel
Ein Programm für die Black Pill sendet auf Befehl DShot an vier Pins, damit der Logic Analyzer das Signal messen kann. An den Pins hängt nur der Analyzer, kein Regler.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an. `pin_test.rs` läuft auf dem Board und ist die Vorlage für Start, Pins und USB.

## Schnittstelle
Befehle über USB, eine Zeile, Ende mit `\n`:
- `<Betriebsart> <Protokoll> <t oder n>`, z. B. `timer 600 n`, `burst 300 n`, `port 150 t`: Betriebsart wählen, `t` mit Telemetrie (umgekehrtes Signal). Antwort `ok\n` oder `fehler\n`.
- `?`: `frames=<Anzahl> failures=<Anzahl> replies=<Anzahl>\n`
- `b`: ROM-Bootloader (`boot::reset_to_bootloader`)

## Vorgaben
- Pins: Motor 1 bis 4 an PA8, PA9, PA10 (TIM1 CH1 bis CH3, Eintrag 1, DMA-Wahl 1) und PB0 (TIM3 CH3, Eintrag 2, DMA-Wahl 0). Konfiguration als `Config` aufbauen (`MotorConfig`, `TimerIOConfig`), Aufteilung mit `bf_fw_stm32::motor_setup::dshot`.
- Alle 1000 µs ein Paket mit den Werten 1000, 1100, 1200, 1300, Prüfsumme mit `bf_drivers::dshot::packet`. Bei `timer` zuerst `replies`, dann `write`; bei `port` zuerst `ready`, dann `write`.
- Ein Wechsel der Betriebsart kommt über einen Neustart: Wahl in eine Zelle von `persistent` schreiben, die sonst niemand nutzt, und `boot::reset()`. So steht nie ein Rest der alten Einrichtung in den Registern. Ohne gültige Wahl nach dem Start: Pins bleiben Eingang, nichts wird gesendet. Gibt es keine freie Zelle, den Wechsel nur einmal je Start erlauben und danach `fehler` melden, der Nutzer startet mit `b` neu.
- Treiber und Puffer als `static`, Zugriff aus Interrupt und Hauptschleife über `cortex_m::interrupt::Mutex<RefCell<…>>`; kritische Abschnitte kurz, nicht in ihnen warten. Interrupts aller Ströme aus `Setup` freigeben und behandeln (F411: DMA2 Strom 1, 2, 5, 6 und DMA1 Strom 2, 7), Vorrang niedriger als SysTick nicht nötig.
- Jeder `unsafe`-Block hat ein `// SAFETY:`. Kein `unwrap`, kein Heap. LED PC13 blinkt mit 1 Hz, solange die Hauptschleife läuft.
- Fehlt eine Abhängigkeit in `firmware/f411/Cargo.toml`: sie sind alle eingetragen.

## Nicht im Umfang
- Flashen und Messen (T-1694), JHEF411, echte Regler

## Fertig wenn
- Test bestanden, `cargo fmt --check` ohne Meldung
