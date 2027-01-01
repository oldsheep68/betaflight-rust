+++
id = "T-692"
title = "STM32G474: USB-Seriell"
status = "done"
layer = "driver"
depends = ["T-415", "T-420", "T-680", "T-682"]
requirements = ["REQ-USB-003"]
targets = []
paths = ["crates/bf-hal-g4/src/usb.rs", "crates/bf-hal-g4/tests/usb.rs"]
context = [
  "crates/bf-hal-stm32/src/mmio.rs:1-22",
  "crates/bf-hal-g4/src/regs.rs",
  "crates/bf-hal-g4/tests/common/mod.rs",
  "crates/bf-hal-at32/src/usb.rs",
  "crates/bf-hal-g4/src/gpio.rs",
  "ref/betaflight/src/platform/STM32/vcp_hal/usbd_conf_stm32g4xx.c:84-116",
]

[[test]]
id = "T-692-T1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test usb'
measure = 'Registerfolge von enable_usb'
expect = 'Takt an, Reset an, Reset aus; andere Bits unverändert'
verifies = ["REQ-USB-003"]

[[test]]
id = "T-692-T2"
level = "host"
command = 'cargo clippy -p bf-hal-g4 --features stm32g474 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Übersetzung für den Chip'
expect = 'Exitcode 0'
+++

# STM32G474: USB-Seriell

## Ziel
Der Chip meldet sich am PC mit derselben USB-Kennung wie das Original (0483:5740), damit die App ihn findet.

## Kontext
Alle Registerzugriffe gehen über `Mmio` (`crate::mmio`), nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

Der G4 hat einen anderen USB-Block als F405 und AT32. Statt `synopsys-usb-otg` wird `stm32-usbd` 0.8 benutzt (schon in `Cargo.toml`). Alles darüber bleibt gleich: Vorlage ist `bf-hal-at32/src/usb.rs`, und `usb_ring` (`pump`, `CdcPort`, `RingSerial`, `Shared`) kommt aus dem STM32-Crate.

Das Trait aus `stm32_usbd`, vollständig:
```rust
pub unsafe trait UsbPeripheral: Send + Sync {
    const REGISTERS: *const ();
    const DP_PULL_UP_FEATURE: bool;
    const EP_MEMORY: *const ();
    const EP_MEMORY_SIZE: usize;
    const EP_MEMORY_ACCESS: MemoryAccess;
    fn enable();
    fn startup_delay();
}
// UsbBus::new(peripheral: USB) -> UsbBusAllocator<UsbBus<USB>>   (kein Endpunktspeicher als Argument)
```

## Schnittstelle
```rust
/// USB: Takt an, Block zurücksetzen.
pub fn enable_usb(m: &impl Mmio);
// alles Weitere unter #[cfg(all(feature = "stm32g474", target_os = "none"))]
pub type UsbSerial = RingSerial<Stm32Clock, fn()>; // Stm32Clock aus crate::time
pub fn init(gpio: &Gpio<HwMmio>, usb_ok: bool, product: &'static str) -> Option<UsbSerial>;
pub fn on_irq();
```

## Vorgaben
- `enable_usb`: `RCC_APB1_USB` in `RCC_APB1ENR1` setzen, zurücklesen, dasselbe Bit in `RCC_APB1RSTR1` setzen und wieder löschen.
- `UsbPeripheral`: `REGISTERS` 0x4000_5C00, `DP_PULL_UP_FEATURE` true, `EP_MEMORY` 0x4000_6000, `EP_MEMORY_SIZE` 1024, `EP_MEMORY_ACCESS` `MemoryAccess::Word16x2`. `enable` ruft `enable_usb(&HwMmio)` in `cortex_m::interrupt::free`. `startup_delay` ist `cortex_m::asm::delay(300)` (mindestens 1 µs bis 252 MHz).
- `init`, `on_irq`, Texte und Reihenfolge wie in der Vorlage, Kennung 0483:5740. Seriennummer wie beim AT32 mit `bf_hal_stm32::usb_serial::serial_from_uid` aus der Chip-ID (`UID_BASE`, drei Worte). Weitere Unterschiede nur: Pins über `crate::gpio` mit `Mode::Alternate { af: 0 }`, Interrupt `stm32_metapac::Interrupt::USB_LP` mit Priorität 0x60 (C: 6).
- `usb_ok` false: `None`, ohne Registerzugriff.
- Der Chip meldet ein Paket, bevor seine Länge im Speicher steht (F-033). Vor jedem Lesen `RX_COUNT_DELAY` = 300 Takte warten, und die Bibliothek nur rufen, wenn `USB_ISTR` etwas meldet.
- `usbGenerateDisconnectPulse` nicht übernehmen: Nach dem Block-Reset ist der Pull-up an D+ aus, der PC sieht das Trennen.
- Test: `enable_usb` mit Startwerten 0 und 0xFFFF_FFFF.

## Nicht im Umfang
- HID, Massenspeicher, Test am Board

## Fertig wenn
- Beide Tests bestanden
