+++
id = "T-684"
title = "STM32G474: Merker über den Reset und ROM-Bootloader"
status = "done"
layer = "driver"
depends = ["T-300"]
requirements = ["REQ-UPD-004"]
targets = []
paths = ["crates/bf-hal-g4/src/persistent.rs", "crates/bf-hal-g4/src/boot.rs", "crates/bf-hal-g4/tests/persistent.rs"]
context = [
  "crates/bf-hal-stm32/src/mmio.rs:1-22",
  "crates/bf-hal-g4/src/regs.rs",
  "crates/bf-hal-g4/tests/common/mod.rs",
  "crates/bf-hal-at32/src/persistent.rs",
  "crates/bf-hal-at32/src/boot.rs",
  "ref/betaflight/src/platform/STM32/persistent.c:63-83",
  "ref/betaflight/src/platform/STM32/persistent.c:122-146",
  "ref/betaflight/src/platform/STM32/system_stm32g4xx.c:113-158",
]

[[test]]
id = "T-684-T1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test persistent'
measure = 'alle Objekte, Schreibfolge, Kaltstart, Software-Reset, Vorbereitung des Sprungs'
expect = 'Wunsch wird genau einmal geliefert, danach gelöscht'
verifies = ["REQ-UPD-004"]

[[test]]
id = "T-684-T2"
level = "host"
command = 'cargo clippy -p bf-hal-g4 --features stm32g474 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Hardwareteil von boot.rs'
expect = 'Exitcode 0'
+++

# STM32G474: Merker über den Reset und ROM-Bootloader

## Ziel
Die App kann den Chip wie beim Original in den ROM-Bootloader schicken.

## Kontext
Alle Registerzugriffe gehen über `Mmio` (`crate::mmio`), nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

Vorlage sind die beiden gleichnamigen Dateien in `bf-hal-at32`.

## Schnittstelle
```rust
// persistent.rs
pub use bf_hal_stm32::persistent::Obj; // Nummer = Backup-Register
pub fn init(m: &impl Mmio);
pub fn read(m: &impl Mmio, o: Obj) -> u32;
pub fn write(m: &impl Mmio, o: Obj, v: u32);
// boot.rs
/// true: Es wurde ein Sprung verlangt. Der Merker ist danach gelöscht.
pub fn take_bootloader_request(m: &impl Mmio) -> bool;
/// Blendet den ROM-Bootloader an Adresse 0 ein.
pub fn map_system_memory(m: &impl Mmio);
#[cfg(target_os = "none")] pub fn check_bootloader_request();
#[cfg(target_os = "none")] pub fn reset() -> !;
#[cfg(target_os = "none")] pub fn reset_to_bootloader() -> !;
```

## Vorgaben
- `read`/`write`: `TAMP_BKP0R + 4 * Nummer`, ein einziger Zugriff. Eine Schreibsperre wie beim AT32 gibt es für diese Register nicht.
- `init`: `RCC_APB1_PWR | RCC_APB1_RTCAPB` in `RCC_APB1ENR1` setzen, das Register einmal zurücklesen, `PWR_CR1_DBP` setzen, `RCC_BDCR_RTCEN` setzen. Ist `RCC_CSR_SFTRSTF` nicht gesetzt oder der Magic-Wert (0x42656631) falsch: Register 1 bis 6 auf 0, danach Magic schreiben. Zum Schluss `RCC_CSR_RMVF` setzen, damit ein alter Software-Reset beim nächsten Einschalten nicht mehr gilt.
- `take_bootloader_request`: `Obj::ResetReason` ist 1 → auf 0 schreiben, `true`. Jeder andere Wert: nichts schreiben, `false`.
- `map_system_memory`: `RCC_APB2_SYSCFG` in `RCC_APB2ENR` setzen, zurücklesen, `SYSCFG_MEMRMP` Bits 0–2 = 1, übrige Bits bleiben. C vergisst den Takt; ohne ihn wirkt das Umschalten nicht.
- `check_bootloader_request`: bei `take_bootloader_request(&HwMmio)` erst `map_system_memory(&HwMmio)`, dann `VTOR` auf 0, dann `cortex_m::asm::bootload(0x1FFF_0000 as *const u32)`. `reset_to_bootloader` schreibt 1 in `ResetReason` und ruft `reset`.
- Option Bytes nie beschreiben.
- Tests: Einschalten, Software-Reset mit richtigem und falschem Magic, alle sieben Objekte einzeln, genaue Schreibfolge von `init`, zweimaliges `take_bootloader_request`, `map_system_memory` mit Startwert 0xFFFF_FFFF und 0.

## Nicht im Umfang
- Absturzzähler (`ResetReason`-Werte ausser 0 und 1), RTC-Takt

## Fertig wenn
- Beide Tests bestanden
