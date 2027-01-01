+++
id = "T-686"
title = "STM32G474: Konfiguration im Flash"
status = "done"
layer = "driver"
depends = ["T-340"]
requirements = ["REQ-CFG-002"]
targets = []
paths = ["crates/bf-hal-g4/src/flash.rs", "crates/bf-hal-g4/tests/flash.rs"]
context = [
  "crates/bf-hal-stm32/src/mmio.rs:1-22",
  "crates/bf-hal-g4/src/regs.rs",
  "crates/bf-hal-g4/tests/common/mod.rs",
  "crates/bf-hal-at32/src/flash.rs",
  "crates/bf-hal-api/src/storage.rs",
  "ref/betaflight/lib/main/STM32G4/Drivers/STM32G4xx_HAL_Driver/Src/stm32g4xx_hal_flash.c:700-717",
]

[[test]]
id = "T-686-T1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test flash'
measure = 'Seitennummern, Doppelworte, Fehler, Zeitgrenzen, ein ganzer Speichervorgang'
expect = 'nur 0x08004000-0x08005FFF wird je gelöscht oder beschrieben'
verifies = ["REQ-CFG-002"]

[[test]]
id = "T-686-T2"
level = "host"
command = 'cargo clippy -p bf-hal-g4 --features stm32g474 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Hardwareteil'
expect = 'Exitcode 0'
+++

# STM32G474: Konfiguration im Flash

## Ziel
Einstellungen bleiben nach dem Ausschalten erhalten, ohne Programmcode zu gefährden.

## Kontext
Alle Registerzugriffe gehen über `Mmio` (`crate::mmio`), nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

Vorlage für Aufbau und Fehlerbehandlung ist `bf-hal-at32/src/flash.rs`, für den Test `bf-hal-at32/tests/flash.rs` (nur bei Bedarf öffnen). Der G4 schreibt immer 8 Byte auf einmal und hat andere Register.

## Schnittstelle
```rust
pub const CONFIG_FLASH_START: u32 = 0x0800_4000;
pub const CONFIG_FLASH_SIZE: usize = 8192;
pub use bf_hal_stm32::flash::FlashError;
/// Flash-Inhalt, getrennt von den Registern.
pub trait FlashMemory { fn bytes(&self) -> &[u8]; /// Zwei Worte, das niederwertige zuerst.
    fn program(&mut self, addr: u32, low: u32, high: u32); }
pub struct ConfigFlash<M: Mmio, C: Clock, F: FlashMemory> { /* … */ }
impl<M: Mmio, C: Clock, F: FlashMemory> ConfigFlash<M, C, F> { pub fn new(m: M, clock: C, memory: F) -> Self; }
impl<M: Mmio, C: Clock, F: FlashMemory> bf_hal_api::storage::Storage for ConfigFlash<M, C, F> { type Error = FlashError; /* … */ }
#[cfg(target_os = "none")] pub struct HwFlashMemory;
```

## Vorgaben
- `begin`: Nur wenn `FLASH_CR_LOCK` gesetzt ist, `FLASH_KEYR` = 0x45670123, dann 0xCDEF89AB; ist `LOCK` danach noch gesetzt: `Protected`. Warten, bis `BSY` = 0 (1 s). `FLASH_SR` = `FLASH_SR_ERRORS | FLASH_SR_EOP` schreiben. Dann alle Seiten des Bereichs löschen, danach Cache leeren (auch nach Fehler).
- Seitengrösse aus `FLASH_OPTR_DBANK`: gesetzt 2048, sonst 4096. Erste Seite = 0x4000 / Seitengrösse, also Seiten 8 bis 11 oder 4 und 5. C rechnet immer mit 2048 und würde im zweiten Fall Programmcode löschen: `C-FIX(F-027)`.
- Seite löschen: in `FLASH_CR` `PNB`, `BKER` und `PG` löschen und `PER | Seite << 3` setzen, dann `STRT` setzen, warten, `PER | PNB` löschen (auch nach Fehler). Beim ersten Fehler abbrechen.
- `write_word`: Prüfungen in dieser Reihenfolge: nicht durch 4 teilbar `Unaligned`, ausserhalb `OutOfRange` (auch bei Überlauf), ohne `begin` `Protected`. Ein Wort an `offset % 8 == 0` wird nur gemerkt; ist schon eines gemerkt: `Sequence`. Das Wort an `offset % 8 == 4` muss direkt auf das gemerkte folgen, sonst `Sequence`; dann das Paar schreiben.
- Paar schreiben: `PG` setzen, `program`, warten, `PG` löschen (auch nach Fehler).
- Warten: `FLASH_SR` lesen, solange `BSY` gesetzt ist. Danach Bits aus `FLASH_SR_ERRORS`: diese Bits zurückschreiben (löscht sie); `WRPERR` → `Protected`, jedes andere → `Sequence`. Grenze über `Clock`: Seite 1 s, Paar 1 ms, sonst `Timeout`. Nach `Timeout` liefert `write_word` bis zum nächsten `begin` `Protected`.
- `finish`: ein noch gemerktes Wort mit 0 als zweitem Wort schreiben (wie `config_streamer_flush`), Cache leeren, `LOCK` setzen. `LOCK` immer, auch nach einem Fehler. Der Fehler wird geliefert, das gemerkte Wort in jedem Fall verworfen.
- Cache leeren: `ICEN` und `DCEN` merken und löschen, `ICRST | DCRST` setzen, wieder löschen, die gemerkten Bits setzen. Übrige Bits von `FLASH_ACR` bleiben.
- `HwFlashMemory::program` prüft Bereich und Ausrichtung auf 8 noch einmal, schreibt beide Worte mit `write_volatile`, dazwischen `cortex_m::asm::isb()`, danach `dsb`. `bytes` liest das echte Flash, nie eine Kopie.
- Interrupts werden wie in C nicht gesperrt.
- Tests: Modell mit 8192 Byte Speicher; Löschen füllt nur die Seite aus `FLASH_CR` mit 0xFF, eine Seite ausserhalb lässt den Test scheitern. Beide `DBANK`-Fälle. Ungerade Wortzahl. Ein ganzer Speicher- und Ladevorgang mit `bf_config::eeprom` wie im AT32-Test.

## Nicht im Umfang
- Option Bytes, Bank 2

## Fertig wenn
- Beide Tests bestanden
