+++
id = "T-430"
title = "Gemeinsamer Startablauf: Absturzzähler, Konfiguration, Kennung"
status = "done"
layer = "board"
depends = ["T-350", "T-400"]
requirements = ["REQ-SAFE-004", "REQ-MSP-002"]
targets = []
paths = ["Cargo.toml", "crates/bf-fw-stm32"]
context = [
  "Cargo.toml:1-60",
  "crates/bf-core/src/app.rs:46-107",
  "crates/bf-sitl/src/main.rs:33-55",
  "crates/bf-sitl/src/main.rs:116-145",
  "crates/bf-hal-stm32/src/clock.rs:80-102",
]

[[test]]
id = "T-430-T1"
level = "host"
command = 'cargo test -p bf-fw-stm32'
measure = 'Fälle nach der Tabelle unter Vorgaben'
expect = 'alle bestanden'
verifies = ["REQ-SAFE-004", "REQ-MSP-002"]

[[test]]
id = "T-430-T2"
level = "host"
command = 'cargo clippy -p bf-fw-stm32 --release --target thumbv7em-none-eabihf --features stm32f411 -- -D warnings && cargo clippy -p bf-fw-stm32 --release --target thumbv7em-none-eabihf --features stm32f405 -- -D warnings'
measure = 'Übersetzung für beide Chips'
expect = 'Exitcode 0'
+++

# Gemeinsamer Startablauf: Absturzzähler, Konfiguration, Kennung

## Ziel
Ein Crate enthält alles, was beim Start auf jedem STM32 gleich ist. Diese Aufgabe schreibt die am PC prüfbaren Teile, T-440 den Ablauf selbst.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
Neues Crate `crates/bf-fw-stm32` (`#![cfg_attr(not(test), no_std)]`), in der Wurzel-`Cargo.toml` unter `members`, `default-members` und `[workspace.dependencies]`. Abhängigkeiten: `bf-core`, `bf-config`, `bf-hal-api`, `bf-hal-stm32`, `cortex-m`, alle mit `workspace = true`.
```toml
[features]
stm32f4 = ["bf-hal-stm32/stm32f4"]
stm32f405 = ["stm32f4", "bf-hal-stm32/stm32f405"]
stm32f411 = ["stm32f4", "bf-hal-stm32/stm32f411"]
pilot-diag = ["bf-core/pilot-diag"]
```
```rust
// board.rs
pub struct BoardDef {
    pub hse_mhz: u8,
    pub target_name: &'static str,        // "STM32F411"
    pub board_identifier: [u8; 4],        // *b"F411"
    pub mcu_type_name: &'static str,      // "STM32F411xE"
    pub board_name: &'static str, pub manufacturer_id: &'static str,
    pub usb_product: &'static str,        // "Betaflight (<board_name>)"
    pub led: Option<Pin>, pub allowed_pins: &'static [Pin],
}
pub fn board_data(def: &BoardDef, uid: [u32; 3]) -> BoardData;
// config.rs
pub fn load_config(image: &[u8], def: &BoardDef) -> Config;
// crash.rs
pub const MAGIC: u32 = 0x4246_4352;
pub fn count(mem: [u32; 2]) -> u32;            // [Prüfmuster, Zähler]; ohne Muster 0
pub fn after_crash(mem: [u32; 2]) -> [u32; 2]; // Zähler + 1, sättigend
pub const CLEARED: [u32; 2];                   // [MAGIC, 0]
pub fn needs_bootloader(mem: [u32; 2]) -> bool; // Zähler >= 3
#[cfg(feature = "stm32f4")] pub fn load() -> [u32; 2];
#[cfg(feature = "stm32f4")] pub fn store(mem: [u32; 2]);
// led.rs
pub fn led_on(now_ms: u32, source: ClockSource) -> bool; // Hse: 500 ms an, 500 ms aus; Hsi: 100/100
```

## Vorgaben
- **Speicher für den Absturzzähler genau so**, das ist geprüft:
```rust
struct Cell(UnsafeCell<MaybeUninit<[u32; 2]>>);
// SAFETY: Zugriff nur beim Start und nach einem Absturz, nie gleichzeitig.
unsafe impl Sync for Cell {}
#[link_section = ".uninit.CRASH"]
static CRASH: Cell = Cell(UnsafeCell::new(MaybeUninit::uninit()));
// load:  unsafe { CRASH.0.get().cast::<[u32; 2]>().read_volatile() }
// store: unsafe { CRASH.0.get().cast::<[u32; 2]>().write_volatile(mem) }
```
  Ein `static` mit Atomics und Anfangswert 0 ist falsch: Der Compiler kennt den Anfangswert, entfernt Lesezugriffe, und der Zähler wirkt nie. Das wurde beobachtet.
- Beim Einschalten steht im RAM Zufall, deshalb das Prüfmuster.
- `load_config`: `eeprom::load` erfolgreich: Ergebnis unverändert. Sonst `Config::new()`, dann in Gruppe 18 die ersten 4 Byte ab Offset 7 auf `board_identifier` und Offset 13 (`hseMhz`) auf `hse_mhz` setzen und `mark_clean()`. **Nichts schreiben.** `cpu_overclock` bleibt 0.
- `board_data`: Felder aus `def`; `capabilities` 1 (nur VCP), `spi_devices` 0, `i2c_devices` 0, `configuration_state` 0, `gyro_rate_hz` 0, `problems` 0, Signatur Nullen, `build_date`, `build_time`, `git_revision`, `build_options` wie in `sitl_board`. Kein Zeitstempel des Builds, damit gleiche Quellen gleiche Abbilder ergeben.
- `led_on` rechnet nur mit `now_ms`; `led_on(0, _)` ist `true`.

| Fall | Erwartung |
|---|---|
| `count([0x1234, 7])`, `count([MAGIC, 2])` | 0, 2 |
| dreimal `after_crash` ab `[zufällig, zufällig]` | erst nach dem dritten `needs_bootloader` |
| zwei Abstürze, `CLEARED`, zwei Abstürze | nie `needs_bootloader` |
| `after_crash([MAGIC, u32::MAX])` | Zähler bleibt `u32::MAX` |
| `load_config` mit 16384 × 0xFF, mit Nullen, mit leerem Slice | Bytes 7 bis 10 der Gruppe 18 sind `F411`, `hseMhz` 25, nicht `is_dirty()` |
| `load_config(spec/contracts/golden/f405-config.bin)` | `boardIdentifier` und `hseMhz` aus dem Abbild, nicht aus `def` |
| `board_data` | alle Felder |
| `led_on` bei 0, 499, 500, 999, 1000 (Hse) und 0, 99, 100, 200 (Hsi) | an, an, aus, aus, an; an, an, aus, an |

## Nicht im Umfang
- Ablauf auf dem Chip (T-440)

## Fertig wenn
- Beide Tests bestanden
