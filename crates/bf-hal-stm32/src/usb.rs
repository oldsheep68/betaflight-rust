// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/vcpf4/usb_bsp.c

//! USB OTG_FS (Full-Speed) als CDC-ACM Serienport.
//!
//! Die Bibliothek (`synopsys-usb-otg`/`usb-device`/`usbd-serial`) übernimmt
//! die Endpunkt- und FIFO-Verwaltung; hier wird nur die Verbindung zum
//! STM32-F4 (Pins, RCC, NVIC) und die Puffer aus T-415 (`usb_ring`) gehängt.
//! Die Bibliothek setzt neben NOVBUSSENS auch VBUSBSEN. Damit zieht der Chip
//! PA9 stark auf Masse; `init` nimmt das wie C zurück, PA9 ist sonst Motor-
//! oder LED-Ausgang.

#[cfg(feature = "stm32f4")]
use crate::gpio::{Gpio, Mode, USB_PINS};
#[cfg(feature = "stm32f4")]
use crate::mmio::{HwMmio, Mmio};
#[cfg(feature = "stm32f4")]
use crate::time::Stm32Clock;
#[cfg(feature = "stm32f4")]
use crate::usb_ring::{pump, CdcPort, RingSerial, Shared};
#[cfg(feature = "stm32f4")]
use core::cell::RefCell;
#[cfg(feature = "stm32f4")]
use cortex_m::interrupt::free;
#[cfg(feature = "stm32f4")]
use cortex_m::peripheral::NVIC;
#[cfg(feature = "stm32f4")]
use cortex_m::singleton;
#[cfg(feature = "stm32f4")]
use cortex_m::Peripherals;
#[cfg(feature = "stm32f4")]
use stm32_metapac::Interrupt;
#[cfg(feature = "stm32f4")]
use synopsys_usb_otg::{UsbBus, UsbPeripheral};
#[cfg(feature = "stm32f4")]
use usb_device::bus::UsbBusAllocator;
#[cfg(feature = "stm32f4")]
use usb_device::prelude::{
    StringDescriptors, UsbDevice, UsbDeviceBuilder, UsbDeviceState, UsbVidPid,
};
#[cfg(feature = "stm32f4")]
use usbd_serial::{SerialPort, USB_CLASS_CDC};

#[cfg(feature = "stm32f4")]
pub type UsbSerial = RingSerial<Stm32Clock, fn()>;

#[cfg(feature = "stm32f4")]
struct OtgFs {
    hclk_hz: u32,
}

#[cfg(feature = "stm32f4")]
type Bus = UsbBus<OtgFs>;

#[cfg(feature = "stm32f4")]
struct Hw {
    dev: UsbDevice<'static, Bus>,
    cdc: SerialPort<'static, Bus>,
}

#[cfg(feature = "stm32f4")]
static HW: cortex_m::interrupt::Mutex<RefCell<Option<Hw>>> =
    cortex_m::interrupt::Mutex::new(RefCell::new(None));

#[cfg(feature = "stm32f4")]
static SHARED: Shared = Shared::new();

#[cfg(feature = "stm32f4")]
unsafe impl UsbPeripheral for OtgFs {
    const REGISTERS: *const () = 0x5000_0000 as *const ();
    const HIGH_SPEED: bool = false;
    const FIFO_DEPTH_WORDS: usize = 320;
    const ENDPOINT_COUNT: usize = 4;

    /// C: src/platform/STM32/vcpf4/usb_bsp.c:91
    fn enable() {
        free(|_| {
            stm32_metapac::RCC
                .ahb2enr()
                .modify(|r| r.set_usb_otg_fsen(true));
            stm32_metapac::RCC
                .ahb2rstr()
                .modify(|r| r.set_usb_otg_fsrst(true));
            stm32_metapac::RCC
                .ahb2rstr()
                .modify(|r| r.set_usb_otg_fsrst(false));
        });
    }

    fn ahb_frequency_hz(&self) -> u32 {
        self.hclk_hz
    }
}

/// C: src/platform/STM32/serial_usb_vcp.c:245 (USBD_Init, CDC)
/// C: src/platform/STM32/vcpf4/usb_bsp.c:79-91 (Pins und OTG_FS-Takt)
#[cfg(feature = "stm32f4")]
pub fn init(gpio: &Gpio, hclk_hz: u32, product: &'static str) -> Option<UsbSerial> {
    // Ohne PLL gibt es keinen 48-MHz-Takt; die Bibliothek würde beim
    // Rücksetzen des USB-Kerns endlos warten.
    if hclk_hz < 48_000_000 {
        return None;
    }
    // Pins zuerst, dann das Gerüst; die Freigabe der Interrupts kommt
    // erst nach dem Befüllen von `HW`, damit kein IRQ auf einen
    // uninitialisierten Treiber trifft.
    for pin in USB_PINS {
        if gpio.configure(*pin, Mode::Alternate { af: 10 }).is_err() {
            return None;
        }
    }

    let ep_memory = singleton!(: [u32; 320] = [0; 320])?;
    let bus = singleton!(: UsbBusAllocator<Bus> = UsbBus::new(OtgFs { hclk_hz }, ep_memory))?;
    let bus: &'static UsbBusAllocator<Bus> = bus;

    let cdc = SerialPort::new(bus);
    // Seriennummer fest wie `USBD_SERIALNUMBER_FS_STRING` (usbd_desc.c:75).
    let dev = UsbDeviceBuilder::new(bus, UsbVidPid(0x0483, 0x5740))
        .strings(&[StringDescriptors::default()
            .manufacturer("Betaflight")
            .product(product)
            .serial_number("0x8000000")])
        .ok()?
        .device_class(USB_CLASS_CDC)
        .build();

    /// Register des USB-Kerns für Stromversorgung und VBUS-Erkennung
    const GCCFG: u32 = 0x5000_0038;
    // C: USB_OTG_CoreInit (usb_core.c:394) setzt nur PWRDWN und NOVBUSSENS.
    HwMmio.modify(GCCFG, 1 << 18 | 1 << 19, 1 << 16 | 1 << 21);

    free(|cs| {
        *HW.borrow(cs).borrow_mut() = Some(Hw { dev, cdc });
    });

    // SAFETY: `set_priority`/`unmask` ändern nur NVIC-Register; `HW` ist
    // bereits befüllt, der Interrupt kann erst danach feuern.
    unsafe {
        let mut nvic = Peripherals::steal().NVIC;
        nvic.set_priority(Interrupt::OTG_FS, 0x80);
        NVIC::unmask(Interrupt::OTG_FS);
    }

    Some(RingSerial::new(&SHARED, Stm32Clock, || {
        NVIC::pend(Interrupt::OTG_FS)
    }))
}

/// C: src/platform/STM32/serial_usb_vcp.c (USB-VCP-Interrupt-Handler)
/// Der Handler läuft nur in `free`, weil `HW` und die Puffer nicht von
/// mehreren Prioritäten gleichzeitig gelesen werden dürfen. `pump` läuft
/// auch bei `poll == false`, sonst blieben ausstehende Bytes stecken.
#[cfg(feature = "stm32f4")]
pub fn on_irq() {
    free(|cs| {
        let mut binding = HW.borrow(cs).borrow_mut();
        let Some(hw) = binding.as_mut() else {
            return;
        };
        hw.dev.poll(&mut [&mut hw.cdc]);
        pump(
            &SHARED,
            hw.dev.state() == UsbDeviceState::Configured,
            &mut hw.cdc,
        );
    });
}

#[cfg(feature = "stm32f4")]
impl CdcPort for SerialPort<'static, Bus> {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        self.read(buf).unwrap_or(0)
    }

    fn write(&mut self, data: &[u8]) -> usize {
        self.write(data).unwrap_or(0)
    }

    fn flush(&mut self) -> bool {
        self.flush().is_ok()
    }
}
