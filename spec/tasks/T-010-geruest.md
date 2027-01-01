+++
id = "T-010"
title = "Workspace mit leeren Crates"
status = "done"
layer = "infra"
depends = []
requirements = []
targets = []
paths = ["Cargo.toml", "Cargo.lock", ".gitignore", "firmware/f405/memory.x", "firmware/f405/build.rs", "crates/*/src/*.rs", "xtask/src/*.rs", "rust-toolchain.toml", ".cargo/config.toml", "crates/*/Cargo.toml", "crates/*/src/lib.rs", "xtask/Cargo.toml", "xtask/src/main.rs", "firmware/f405/Cargo.toml", "firmware/f405/src/main.rs"]

[[test]]
id = "T-010-T1"
level = "host"
command = 'cargo test --workspace --exclude fw-f405 && cargo clippy --workspace --exclude fw-f405 --all-targets -- -D warnings'
measure = 'Build aller PC-Crates'
expect = 'Exitcode 0'

[[test]]
id = "T-010-T2"
level = "host"
command = 'cargo build -p fw-f405 --release --target thumbv7em-none-eabihf'
measure = 'Build der leeren Firmware'
expect = 'Exitcode 0'
+++

# Workspace mit leeren Crates

## Ziel
Alle Crates der Pilotphase existieren, bauen und enthalten schon ihre Modul-Listen. Spätere Aufgaben ändern keine `Cargo.toml` und keine `lib.rs` mehr.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
Crates und ihre Module (je Modul eine leere Datei mit Lizenzkopf):

| Crate | Pfad | Module | Abhängigkeiten |
|---|---|---|---|
| bf-common | crates/bf-common | crc, sbuf, typeconv, printf, filter | libm 0.2; dev: bf-oracle |
| bf-hal-api | crates/bf-hal-api | clock, serial, storage | - |
| bf-config | crates/bf-config | pg, eeprom, version, gen_pg, gen_cli | bf-common, bf-hal-api; dev: toml 0.8 |
| bf-msp | crates/bf-msp | parser, encoder, ident, status | bf-common, bf-config |
| bf-cli | crates/bf-cli | print, shell, value, set, dump | bf-common, bf-config |
| bf-core | crates/bf-core | sched (Ordner mit mod, queue, run), port, app | bf-common, bf-config, bf-hal-api, bf-msp, bf-cli |
| bf-oracle | crates/bf-oracle | (T-020) | build: cc 1 |
| bf-sitl | crates/bf-sitl | (T-350) | bf-core |
| bf-hal-stm32 | crates/bf-hal-stm32 | persistent, boot, clock, time, gpio, usb, flash | bf-hal-api, cortex-m 0.7, stm32-metapac 21 (default-features = false), synopsys-usb-otg 0.5 (Feature fs), usb-device 0.3, usbd-serial 0.2 |
| fw-f405 | firmware/f405 | main | bf-core, bf-hal-stm32, cortex-m-rt 0.7 mit Features `set-vtor`, `set-sp` |
| xtask | xtask | gen_pg, gen_cli, build, check_gpio | toml 0.8, serde 1 |

## Vorgaben
- `set-vtor` ist nötig: Nach `dfu-util … :leave` zeigt VTOR sonst noch auf den ROM-Bootloader. Das C-Original setzt VTOR ebenfalls.
- Die Module von xtask enthalten je `pub fn run(args: &[String]) -> std::process::ExitCode`, `main.rs` verteilt `gen-pg`, `gen-cli`, `build`, `check-layout` (in `build`), `check-gpio`.
- Edition 2021, `resolver = "2"`, `default-members` = alle ausser `fw-f405`.
- Alle Bibliotheken ausser `bf-oracle`, `bf-sitl`: `#![cfg_attr(not(test), no_std)]`. `#![forbid(unsafe_code)]` in allen ausser `bf-hal-*`, `fw-f405`, `bf-oracle`.
- `bf-hal-stm32` hat Feature `stm32f405`, das `stm32-metapac/stm32f405rg`, `/pac` und `/rt` aktiviert. Die Modul-Liste in `lib.rs` ist unbedingt; innerhalb der Module steht nur der Registerzugriff unter `#[cfg(feature = "stm32f405")]`. So baut das Crate auf dem PC und reine Rechnungen sind dort testbar.
- `bf-oracle` ist überall nur `dev-dependency`.
- Release-Profil: `opt-level = "s"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `debug = 2`. Dazu `overflow-checks = false`.
- `.cargo/config.toml`: für `thumbv7em-none-eabihf` `rustflags = ["-C", "link-arg=-Tlink.x"]`; Alias `xtask = "run -p xtask --"`.
- `fw-f405`: `cortex_m_rt::entry` mit Endlosschleife, Panic-Handler `cortex_m::peripheral::SCB::sys_reset()`, vorläufige `memory.x` mit FLASH 1024K und RAM 128K. T-300 ersetzt sie.
- Projektordner als Git-Repository anlegen: `.gitignore` mit `target/` und `ref/`.

- Über die Tabelle hinaus ergänzt, damit spätere Aufgaben kein `Cargo.toml` ändern: `toml` als dev-dependency von `bf-msp` (T-180), direkte Abhängigkeiten von `bf-sitl` und `fw-f405` auf die benutzten Crates, `stm32-metapac` in `fw-f405` für die Vektortabelle, Feature `pilot-diag` (T-360).

## Nicht im Umfang
- Inhalt der Module
- CI

## Fertig wenn
- Beide Tests bestanden
- `cargo tree -p bf-common -e normal` zeigt nur libm
