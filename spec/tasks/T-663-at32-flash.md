+++
id = "T-663"
title = "AT32F435: Konfiguration im Flash"
status = "done"
layer = "driver"
depends = ["T-340"]
requirements = ["REQ-CFG-002"]
targets = []
paths = ["crates/bf-hal-at32/src/flash.rs", "crates/bf-hal-at32/tests/flash.rs"]
context = [
  "crates/bf-hal-at32/src/mmio.rs",
  "crates/bf-hal-at32/tests/common/mod.rs",
  "crates/bf-hal-at32/src/regs.rs",
  "crates/bf-hal-api/src/storage.rs",
  "ref/betaflight/src/platform/common/stm32/config_flash.c:619-650",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:239-256",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:288-294",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:355-369",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_flash.c:606-618",
]

[[test]]
id = "T-663-T1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test flash'
measure = 'jeder Offset 0 bis 20000, Folge der Registerzugriffe, Fehler und Zeitgrenzen, ganzer Speichervorgang mit bf_config::eeprom'
expect = 'Schreiben und Löschen nur in 0x08004000-0x08007FFF; acht Sektoren zu 2 KiB; gesperrt auch nach Fehler'
verifies = ["REQ-CFG-002"]

[[test]]
id = "T-663-T2"
level = "host"
command = 'cargo clippy -p bf-hal-at32 --features at32f435 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Übersetzen für den Chip'
expect = 'Exitcode 0'
+++

# AT32F435: Konfiguration im Flash

## Ziel
Einstellungen bleiben nach dem Ausschalten erhalten, ohne Programmcode zu gefährden.

## Kontext
Alle Registerzugriffe gehen über `Mmio`, nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

Muster für Aufbau und Test: `crates/bf-hal-stm32/src/flash.rs` und `tests/flash.rs`. Nur bei Bedarf öffnen.

## Schnittstelle
```rust
pub const CONFIG_FLASH_START: u32 = 0x0800_4000;
pub const CONFIG_FLASH_SIZE: usize = 16384;
pub const SECTOR_SIZE: usize = 2048;
pub use bf_hal_stm32::flash::FlashError;
/// Flash-Inhalt, getrennt von den Registern.
pub trait FlashMemory { fn bytes(&self) -> &[u8]; fn program(&mut self, addr: u32, word: u32);
    /// Sperrt alle Interrupts, liefert ob sie vorher offen waren.
    fn irq_off(&mut self) -> bool; fn irq_restore(&mut self, were_on: bool); }
pub struct ConfigFlash<M: Mmio, C: Clock, F: FlashMemory> { /* … */ }
impl<M: Mmio, C: Clock, F: FlashMemory> ConfigFlash<M, C, F> { pub fn new(m: M, clock: C, memory: F) -> Self; }
impl<M: Mmio, C: Clock, F: FlashMemory> bf_hal_api::storage::Storage for ConfigFlash<M, C, F> { type Error = FlashError; /* … */ }
#[cfg(target_os = "none")] pub struct HwFlashMemory;
```

## Vorgaben
- `begin`: `FLASH_UNLOCK` = 0x45670123, dann 0xCDEF89AB. Merker löschen: `FLASH_STS` = `ODF | PRGMERR | EPPERR`. Dann alle 8 Sektoren löschen. Bank 2 wird nie entsperrt, die Konfiguration liegt in Bank 1.
- Sektor löschen: `SECERS` setzen, `FLASH_ADDR` = Sektoranfang, `ERSTR` setzen, warten, `SECERS` löschen (auch nach Fehler). Beim ersten Fehler abbrechen.
- `write_word`: Prüfungen in dieser Reihenfolge vor jedem Zugriff: nicht durch 4 teilbar `Unaligned`, ausserhalb `OutOfRange` (auch bei Überlauf), ohne `begin` `Protected`. Dann `FPRGM` setzen, `program`, warten, `FPRGM` löschen (auch nach Fehler).
- Warten: `FLASH_STS` lesen, solange `OBF` gesetzt ist. Danach `PRGMERR` → `Sequence`, `EPPERR` → `Protected`. Grenze über `Clock`: Löschen 1 s, Wort 1 ms, sonst `Timeout`.
- Zeitgrenze erreicht: Die Hardware arbeitet noch. `FPRGM`/`SECERS` löschen, Fehler liefern; alle weiteren `write_word` bis zum nächsten `begin` ebenfalls `Protected`.
- `finish`: `OPLK` setzen, immer, auch nach einem Fehler.
- Wie in C laufen Löschen eines Sektors und Schreiben eines Worts je mit gesperrten Interrupts (`irq_off` … `irq_restore`, auch bei Fehler und Zeitgrenze). Zwischen zwei Sektoren sind sie wieder offen. `HwFlashMemory` benutzt `cortex_m::register::primask` und `cortex_m::interrupt::disable`/`enable`.
- `HwFlashMemory::program` prüft Bereich und Ausrichtung noch einmal, schreibt mit `write_volatile`, danach `dsb`. `bytes` liest das echte Flash, nie eine Kopie.
- Tests: Modell mit 16384 Byte; Löschen füllt nur den Sektor aus `FLASH_ADDR` mit 0xFF. Ein ganzer Speicher- und Ladevorgang mit `bf_config::eeprom` wie im STM32-Test.

## Nicht im Umfang
- AT32F435M (4-KiB-Sektoren), User System Data, Schutzbits

## Fertig wenn
- Beide Tests bestanden
