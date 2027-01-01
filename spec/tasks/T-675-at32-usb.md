+++
id = "T-675"
title = "AT32F435: USB-Seriell"
status = "done"
layer = "driver"
depends = ["T-420", "T-655", "T-658"]
requirements = ["REQ-USB-002"]
targets = []
paths = ["crates/bf-hal-at32/src/usb.rs", "crates/bf-hal-at32/tests/usb.rs"]
context = [
  "crates/bf-hal-at32/src/mmio.rs",
  "crates/bf-hal-at32/src/regs.rs",
  "crates/bf-hal-stm32/src/usb.rs",
  "ref/betaflight/src/platform/AT32/serial_usb_vcp_at32f4.c:517-540",
]

[[test]]
id = "T-675-T1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test usb'
measure = 'Registerzugriffe von enable_otg'
expect = 'Takt an, Reset an, Reset aus; andere Bits bleiben'

[[test]]
id = "T-675-T2"
level = "host"
command = 'cargo clippy -p bf-hal-at32 --features at32f435 --release --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Übersetzen für den Chip'
expect = 'Exitcode 0'
verifies = ["REQ-USB-002"]
+++

# AT32F435: USB-Seriell

## Ziel
Der Chip meldet sich am PC mit derselben USB-Kennung wie das Original (2e3c:5740, Seriennummer aus der Chip-ID), damit die App ihn findet.

## Kontext
Der USB-Kern stammt vom selben Hersteller wie beim STM32F4 und liegt an derselben Adresse. `GUID` ist 0x2000 (gemessen, die Registerbeschreibung nennt 0x1000). `synopsys-usb-otg` löscht darum `GCCFG` Bit 21 (VBUSIG); nach dem Aufbau des USB-Geräts muss es mit `ignore_vbus` wieder gesetzt werden, sonst meldet sich das Board nicht.
Vorlage ist `bf-hal-stm32/src/usb.rs`. `usb_ring` (`pump`, `CdcPort`, `RingSerial`, `Shared`) aus dem STM32-Crate benutzen, nicht kopieren.

## Schnittstelle
```rust
/// OTGFS1: Takt an, Block zurücksetzen.
pub fn enable_otg(m: &impl Mmio);
// alles Weitere unter #[cfg(feature = "at32f435")]
pub type UsbSerial = RingSerial<Stm32Clock, fn()>; // Stm32Clock aus crate::time, nur Cortex-M
pub fn init(gpio: &Gpio<HwMmio>, hclk_hz: u32, product: &'static str) -> Option<UsbSerial>;
pub fn on_irq();
```

## Vorgaben
- `enable_otg`: `CRM_AHBEN2_OTGFS1` in `CRM_AHBEN2` setzen, dasselbe Bit in `CRM_AHBRST2` setzen und wieder löschen.
- `UsbPeripheral`: `REGISTERS` 0x5000_0000, `HIGH_SPEED` false, `FIFO_DEPTH_WORDS` 320, `ENDPOINT_COUNT` 4. `enable` ruft `enable_otg(&HwMmio)` in `cortex_m::interrupt::free`.
- `init`, `on_irq`, Kennung, Texte, Seriennummer und Reihenfolge wie in der Vorlage. Unterschiede nur: Pins über `crate::gpio`, Interrupt `at32f4xx_pac::at32f435::Interrupt::OTGFS1`.
- `hclk_hz` unter 48 MHz: `None`.
- PA9 nicht anfassen. `usbGenerateDisconnectPulse` nicht übernehmen, die Bibliothek trennt beim Start selbst.

## Nicht im Umfang
- OTGFS2, HID, Test am Board

## Fertig wenn
- Beide Tests bestanden
