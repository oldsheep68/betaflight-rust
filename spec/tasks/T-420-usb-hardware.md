+++
id = "T-420"
title = "USB: OTG_FS anschliessen und Echo-Programm"
status = "done"
layer = "driver"
depends = ["T-405", "T-415"]
requirements = ["REQ-USB-001"]
targets = []
paths = ["crates/bf-hal-stm32/src/usb.rs", "firmware/f411/examples/usb_echo.rs"]
context = [
  "crates/bf-hal-stm32/src/usb_ring.rs",
  "firmware/f411/src/main.rs",
  "firmware/f411/src/board.rs",
]

[[test]]
id = "T-420-T1"
level = "host"
command = 'cargo xtask build --board STM32F411 --example usb_echo --out dist/bp_usb_echo.hex --report-size && cargo xtask check-layout --board STM32F411 --hex dist/bp_usb_echo.hex && cargo xtask build --board STM32F411 --example usb_echo --features hse8 --out dist/bp_usb_echo_hse8.hex'
measure = 'Echo-Programm für beide Quarze'
expect = 'Exitcode 0'

[[test]]
id = "T-420-T2"
level = "host"
command = 'cargo clippy -p bf-hal-stm32 --release --target thumbv7em-none-eabihf --features stm32f405 -- -D warnings && cargo clippy -p fw-f411 --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo xtask check-gpio && cargo test -p bf-hal-stm32'
measure = 'beide Chips übersetzen, kein GPIO-Zugriff ausserhalb gpio.rs'
expect = 'Exitcode 0'
+++

# USB: OTG_FS anschliessen und Echo-Programm

## Ziel
Die Puffer aus T-415 hängen am USB-Kern. Ein kleines Programm schickt jedes empfangene Byte zurück. Ob es auf dem Board läuft, zeigt T-455.

## Kontext
Das folgende Gerüst wurde für beide Chips ohne Warnung übersetzt. Es ist noch nicht auf Hardware gelaufen. Übernehmen und ergänzen:
```rust
#[cfg(feature = "stm32f4")]
mod hw {
    use core::cell::RefCell;
    use cortex_m::{interrupt::Mutex, peripheral::NVIC, singleton};
    use stm32_metapac::{Interrupt, RCC};
    use synopsys_usb_otg::{UsbBus, UsbPeripheral};
    use usb_device::bus::UsbBusAllocator;
    use usb_device::device::{StringDescriptors, UsbDevice, UsbDeviceBuilder, UsbDeviceState, UsbVidPid};
    use usbd_serial::{SerialPort, USB_CLASS_CDC};

    struct OtgFs { hclk_hz: u32 }
    // SAFETY: OTG_FS des STM32F405/F411; einzige Instanz, siehe `init`.
    unsafe impl UsbPeripheral for OtgFs {
        const REGISTERS: *const () = 0x5000_0000 as *const ();
        const HIGH_SPEED: bool = false;
        const FIFO_DEPTH_WORDS: usize = 320;
        const ENDPOINT_COUNT: usize = 4;
        fn enable() {
            cortex_m::interrupt::free(|_| {
                RCC.ahb2enr().modify(|r| r.set_usb_otg_fsen(true));
                RCC.ahb2rstr().modify(|r| r.set_usb_otg_fsrst(true));
                RCC.ahb2rstr().modify(|r| r.set_usb_otg_fsrst(false));
            });
        }
        fn ahb_frequency_hz(&self) -> u32 { self.hclk_hz }
    }
    type Bus = UsbBus<OtgFs>;
    struct Hw { dev: UsbDevice<'static, Bus>, cdc: SerialPort<'static, Bus> }
    static HW: Mutex<RefCell<Option<Hw>>> = Mutex::new(RefCell::new(None));

    // in init:
    let ep_memory = singleton!(: [u32; 320] = [0; 320])?;
    let bus = singleton!(: UsbBusAllocator<Bus> = UsbBus::new(OtgFs { hclk_hz }, ep_memory))?;
    let bus: &'static UsbBusAllocator<Bus> = bus;
    let cdc = SerialPort::new(bus);
    let dev = UsbDeviceBuilder::new(bus, UsbVidPid(0x0483, 0x5740))
        .strings(&[StringDescriptors::default().manufacturer("Betaflight").product(product).serial_number(serial)])
        .ok()?.device_class(USB_CLASS_CDC).build();
    // Priorität und Freigabe:
    unsafe { cortex_m::Peripherals::steal().NVIC.set_priority(Interrupt::OTG_FS, 0x80); NVIC::unmask(Interrupt::OTG_FS); }
}
```

## Schnittstelle
```rust
// usb.rs, alles unter #[cfg(feature = "stm32f4")]
pub type UsbSerial = RingSerial<Stm32Clock, fn()>;
/// None beim zweiten Aufruf oder wenn die Pins nicht erlaubt sind.
pub fn init(gpio: &Gpio, hclk_hz: u32, product: &'static str) -> Option<UsbSerial>;
/// Aus dem Interrupt OTG_FS.
pub fn on_irq();
```

## Vorgaben
- `init`: zuerst PA11 und PA12 (`USB_PINS`) mit `gpio.configure(pin, Mode::Alternate { af: 10 })`, dann das Gerüst, `HW` füllen, **erst danach** den Interrupt freigeben.
- Seriennummer fest `"0x8000000"`, wie `USBD_SERIALNUMBER_FS_STRING` in C.
- `on_irq`: in `cortex_m::interrupt::free`: `dev.poll(&mut [&mut cdc])`, danach **immer** `usb_ring::pump(&SHARED, dev.state() == UsbDeviceState::Configured, &mut port)`, auch wenn `poll` `false` liefert. Sonst bleibt ein Auftrag aus der Hauptschleife liegen.
- `kick` ist `NVIC::pend(Interrupt::OTG_FS)`.
- `CdcPort` für `SerialPort`: `read`/`write` mit `unwrap_or(0)`; `flush` ist `cdc.flush().is_ok()`.
- Die Bibliothek schaltet die VBUS-Erkennung selbst ab. PA9 nicht anfassen.
- **`usb_echo.rs`:** Start wie `main.rs` (gleiche Prüfungen, gleiches Blinken), Handler `OTG_FS` (`#[stm32_metapac::interrupt]`) ruft `usb::on_irq()`. Produkttext `Betaflight (BLACKPILLF411)`. `board.rs` mit `#[path = "../src/board.rs"] mod board;` einbinden. Schleife: bis 64 Byte mit `read` sammeln, dann mit `write` in einer Schleife ausgeben, bis alles angenommen ist. **Nicht** `write_all`, das verwirft nach 50 ms. Bricht die Verbindung ab, den Rest verwerfen.

## Nicht im Umfang
- HID, Massenspeicher
- Test auf dem Board (T-455)

## Fertig wenn
- Beide Tests bestanden
