+++
id = "T-660"
title = "AT32F435: Merker über den Reset und ROM-Bootloader"
status = "done"
layer = "driver"
depends = ["T-300"]
requirements = ["REQ-UPD-003"]
targets = []
paths = ["crates/bf-hal-at32/src/persistent.rs", "crates/bf-hal-at32/src/boot.rs", "crates/bf-hal-at32/tests/persistent.rs"]
context = [
  "crates/bf-hal-at32/src/mmio.rs",
  "crates/bf-hal-at32/tests/common/mod.rs",
  "crates/bf-hal-at32/src/regs.rs",
  "ref/betaflight/src/platform/AT32/persistent_at32bsp.c:33-69",
  "ref/betaflight/src/platform/AT32/system_at32f43x.c:95-139",
  "crates/bf-hal-stm32/src/persistent.rs:10-32",
  "crates/bf-hal-stm32/src/boot.rs",
]

[[test]]
id = "T-660-T1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test persistent'
measure = 'Reset-Arten, Magic, Merker für den Bootloader'
expect = 'Merker überleben nur einen Software-Reset; der Wunsch nach dem Bootloader wird genau einmal erfüllt'
verifies = ["REQ-UPD-003"]

[[test]]
id = "T-660-T2"
level = "host"
command = 'cargo clippy -p bf-hal-at32 --features at32f435 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Übersetzen für den Chip'
expect = 'Exitcode 0'
+++

# AT32F435: Merker über den Reset und ROM-Bootloader

## Ziel
Die App kann den Chip wie beim Original in den ROM-Bootloader schicken.

## Kontext
Alle Registerzugriffe gehen über `Mmio`, nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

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
#[cfg(target_os = "none")] pub fn check_bootloader_request();
#[cfg(target_os = "none")] pub fn reset() -> !;
#[cfg(target_os = "none")] pub fn reset_to_bootloader() -> !;
```

## Vorgaben
- `read`: `ERTC_BPR0 + 4 * Nummer`.
- `write`: `ERTC_WP` = 0xCA, dann 0x53, Wert schreiben, `ERTC_WP` = 0xFF. C entsperrt und sperrt dabei doppelt, einmal genügt.
- `init`: PWC-Takt in `CRM_APB1EN` an, `PWC_CTRL_BPWEN` setzen. Ist `CRM_CTRLSTS_SWRSTF` nicht gesetzt oder der Magic-Wert (`'B' 'e' 'f' '1'`, 0x42656631) falsch: Register 1 bis 6 auf 0, danach Magic schreiben. Zum Schluss `CRM_CTRLSTS_RSTFC` setzen, damit ein alter Software-Reset beim nächsten Einschalten nicht mehr gilt.
- `take_bootloader_request`: `Obj::ResetReason` ist 1 → auf 0 schreiben, `true`. Jeder andere Wert: nichts schreiben, `false`.
- Hardwareteil wie `bf-hal-stm32/src/boot.rs` mit `HwMmio`: `VTOR` auf 0, dann `cortex_m::asm::bootload(0x1FFF_0000 as *const u32)`. `reset_to_bootloader` schreibt 1 in `ResetReason` und ruft `reset`.
- **User System Data nie beschreiben.** `init_sram_config` in `system_at32f43x.c` wird nicht übernommen: Es löscht auch die Schutzbytes. Die Firmware kommt mit jeder RAM-Einstellung aus (T-678).
- Tests: Einschalten, Software-Reset mit richtigem und falschem Magic, alle sieben Objekte einzeln, genaue Schreibfolge von `write`, zweimaliges `take_bootloader_request`.

## Nicht im Umfang
- Absturzzähler (`ResetReason`-Werte ausser 0 und 1)

## Fertig wenn
- Beide Tests bestanden
