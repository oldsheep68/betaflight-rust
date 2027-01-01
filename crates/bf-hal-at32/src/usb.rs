// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/serial_usb_vcp_at32f4.c

//! USB OTGFS1 (Full-Speed) als CDC-ACM Serienport.
//!
//! Die Bibliothek (`synopsys-usb-otg`/`usb-device`/`usbd-serial`) übernimmt
//! die Endpunkt- und FIFO-Verwaltung; hier wird nur die Verbindung zum
//! AT32F435 (Pins, Takt, NVIC) und die Puffer aus T-415 (`usb_ring`) gehängt.
//! PA9 (VBUS) wird nicht angerührt und `usbGenerateDisconnectPulse` entfällt,
//! die Bibliothek trennt beim Start selbst. Der USB-Kern liegt wie beim
//! STM32F4 an 0x5000_0000. `GUID` ist 0x2000 (gemessen am DAKEFPVF435; die
//! Registerbeschreibung nennt 0x1000): `synopsys-usb-otg` nimmt darum den Zweig
//! des F446 und löscht `GCCFG` Bit 21. Beim AT32 schaltet das die Prüfung der
//! USB-Spannung an PA9 ein; `ignore_vbus` hebt das wieder auf.

use crate::mmio::Mmio;
use crate::regs::{CRM_AHBEN2, CRM_AHBEN2_OTGFS1, CRM_AHBRST2, OTGFS1_GCCFG, OTGFS1_GCCFG_VBUSIG};

/// OTGFS1: Takt an, Block zurücksetzen.
///
/// C: Takt in src/platform/AT32/serial_usb_vcp_at32f4.c:527
/// (`crm_periph_clock_enable(OTG_CLOCK, TRUE)`); das Setzen und Löschen des
/// Reset-Bits wie in der STM32-Vorlage (src/platform/STM32/vcpf4/usb_bsp.c:85-91).
pub fn enable_otg(m: &impl Mmio) {
    m.modify(CRM_AHBEN2, 0, CRM_AHBEN2_OTGFS1);
    m.modify(CRM_AHBRST2, 0, CRM_AHBEN2_OTGFS1);
    m.modify(CRM_AHBRST2, CRM_AHBEN2_OTGFS1, 0);
}

/// USB-Spannung an PA9 nicht beachten; nach dem Start der Bibliothek aufrufen.
///
/// C: `gccfg_bit.vbusig = TRUE` in `usbd_init`
/// (lib/main/AT32F43x/middlewares/usb_drivers/src/usb_core.c).
pub fn ignore_vbus(m: &impl Mmio) {
    m.modify(OTGFS1_GCCFG, 0, OTGFS1_GCCFG_VBUSIG);
}

#[cfg(all(feature = "at32f435", target_os = "none"))]
use crate::gpio::{Gpio, Mode, USB_PINS};
#[cfg(all(feature = "at32f435", target_os = "none"))]
use crate::mmio::HwMmio;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use crate::regs::MCU_ID1;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use crate::time::Stm32Clock;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use at32f4xx_pac::at32f435::Interrupt;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use bf_hal_stm32::usb_ring::{pump, CdcPort, RingSerial, Shared};
#[cfg(all(feature = "at32f435", target_os = "none"))]
use bf_hal_stm32::usb_serial::serial_from_uid;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use core::cell::RefCell;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use cortex_m::interrupt::free;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use cortex_m::peripheral::NVIC;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use cortex_m::singleton;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use cortex_m::Peripherals;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use synopsys_usb_otg::{UsbBus, UsbPeripheral};
#[cfg(all(feature = "at32f435", target_os = "none"))]
use usb_device::bus::UsbBusAllocator;
#[cfg(all(feature = "at32f435", target_os = "none"))]
use usb_device::prelude::{
    StringDescriptors, UsbDevice, UsbDeviceBuilder, UsbDeviceState, UsbVidPid,
};
#[cfg(all(feature = "at32f435", target_os = "none"))]
use usbd_serial::{SerialPort, USB_CLASS_CDC};

/// C: Vorlage src/platform/STM32/vcpf4/usb_bsp.c (`UsbSerial`).
#[cfg(all(feature = "at32f435", target_os = "none"))]
pub type UsbSerial = RingSerial<Stm32Clock, fn()>;

#[cfg(all(feature = "at32f435", target_os = "none"))]
struct OtgFs {
    hclk_hz: u32,
}

#[cfg(all(feature = "at32f435", target_os = "none"))]
type Bus = UsbBus<OtgFs>;

/// Lokaler Wrapper um `SerialPort`: `CdcPort` stammt aus `bf-hal-stm32`,
/// `SerialPort` aus `usbd-serial`, ein direkter `impl` verletzt die
/// Orphan-Regel (in der STM32-Vorlage ist `CdcPort` noch lokal).
#[cfg(all(feature = "at32f435", target_os = "none"))]
struct Cdc(SerialPort<'static, Bus>);

#[cfg(all(feature = "at32f435", target_os = "none"))]
struct Hw {
    dev: UsbDevice<'static, Bus>,
    cdc: Cdc,
}

#[cfg(all(feature = "at32f435", target_os = "none"))]
static HW: cortex_m::interrupt::Mutex<RefCell<Option<Hw>>> =
    cortex_m::interrupt::Mutex::new(RefCell::new(None));

#[cfg(all(feature = "at32f435", target_os = "none"))]
static SHARED: Shared = Shared::new();

// SAFETY: `OtgFs` beschreibt nur Registeradresse und Taktrate des OTGFS1;
// `enable` schaltet über `enable_otg` ein, die übrige Hardware liegt in der
// Bibliothek.
#[cfg(all(feature = "at32f435", target_os = "none"))]
unsafe impl UsbPeripheral for OtgFs {
    const REGISTERS: *const () = 0x5000_0000 as *const ();
    const HIGH_SPEED: bool = false;
    const FIFO_DEPTH_WORDS: usize = 320;
    const ENDPOINT_COUNT: usize = 4;

    /// C: src/platform/AT32/serial_usb_vcp_at32f4.c:527
    /// (`crm_periph_clock_enable(OTG_CLOCK, TRUE)`).
    fn enable() {
        free(|_| enable_otg(&HwMmio));
    }

    fn ahb_frequency_hz(&self) -> u32 {
        self.hclk_hz
    }
}

/// C: src/platform/AT32/serial_usb_vcp_at32f4.c:517-540 (`usbVcpInit`);
/// Kennung, Texte und Seriennummer wie in der Vorlage
/// (src/platform/STM32/vcpf4/usb_bsp.c:79-91 und src/platform/STM32/serial_usb_vcp.c:245).
#[cfg(all(feature = "at32f435", target_os = "none"))]
pub fn init(gpio: &Gpio<HwMmio>, hclk_hz: u32, product: &'static str) -> Option<UsbSerial> {
    // Ohne 48-MHz-Takt würde die Bibliothek beim Rücksetzen des USB-Kerns
    // endlos warten.
    if hclk_hz < 48_000_000 {
        return None;
    }
    // Pins zuerst, dann das Gerüst; die Freigabe des Interrupts kommt
    // erst nach dem Befüllen von `HW`, damit kein IRQ auf einen
    // uninitialisierten Treiber trifft. PA9 (VBUS) bleibt unberührt.
    for pin in USB_PINS {
        if gpio.configure(*pin, Mode::Alternate { af: 10 }).is_err() {
            return None;
        }
    }

    let ep_memory = singleton!(: [u32; 320] = [0; 320])?;
    let bus = singleton!(: UsbBusAllocator<Bus> = UsbBus::new(OtgFs { hclk_hz }, ep_memory))?;
    let bus: &'static UsbBusAllocator<Bus> = bus;

    let cdc = Cdc(SerialPort::new(bus));
    // Kennung und Seriennummer wie im Original (src/platform/AT32/cdc_desc.h:58).
    let id = [0, 4, 8].map(|offset| HwMmio.read(MCU_ID1 + offset));
    let serial = singleton!(: [u8; 12] = serial_from_uid(id))?;
    let serial: &'static str = core::str::from_utf8(serial).ok()?;
    let dev = UsbDeviceBuilder::new(bus, UsbVidPid(0x2E3C, 0x5740))
        .strings(&[StringDescriptors::default()
            .manufacturer("Betaflight")
            .product(product)
            .serial_number(serial)])
        .ok()?
        .device_class(USB_CLASS_CDC)
        .build();
    // `build` hat die Bibliothek gestartet und dabei VBUSIG gelöscht.
    ignore_vbus(&HwMmio);

    free(|cs| {
        *HW.borrow(cs).borrow_mut() = Some(Hw { dev, cdc });
    });

    // SAFETY: `set_priority`/`unmask` ändern nur NVIC-Register; `HW` ist
    // bereits befüllt, der Interrupt kann erst danach feuern.
    unsafe {
        let mut nvic = Peripherals::steal().NVIC;
        nvic.set_priority(Interrupt::OTGFS1, 0x80);
        NVIC::unmask(Interrupt::OTGFS1);
    }

    Some(RingSerial::new(&SHARED, Stm32Clock, || {
        NVIC::pend(Interrupt::OTGFS1)
    }))
}

/// C: src/platform/AT32/serial_usb_vcp_at32f4.c (`OTGFS1_IRQHandler`),
/// wie in der Vorlage (src/platform/STM32/serial_usb_vcp.c).
/// Der Handler läuft nur in `free`, weil `HW` und die Puffer nicht von
/// mehreren Prioritäten gleichzeitig gelesen werden dürfen. `pump` läuft
/// auch bei `poll == false`, sonst blieben ausstehende Bytes stecken.
#[cfg(all(feature = "at32f435", target_os = "none"))]
pub fn on_irq() {
    free(|cs| {
        let mut binding = HW.borrow(cs).borrow_mut();
        let Some(hw) = binding.as_mut() else {
            return;
        };
        hw.dev.poll(&mut [&mut hw.cdc.0]);
        pump(
            &SHARED,
            hw.dev.state() == UsbDeviceState::Configured,
            &mut hw.cdc,
        );
    });
}

#[cfg(all(feature = "at32f435", target_os = "none"))]
impl CdcPort for Cdc {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        self.0.read(buf).unwrap_or(0)
    }

    fn write(&mut self, data: &[u8]) -> usize {
        self.0.write(data).unwrap_or(0)
    }

    fn flush(&mut self) -> bool {
        self.0.flush().is_ok()
    }
}
