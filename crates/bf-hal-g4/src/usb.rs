// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/vcp_hal/usbd_conf_stm32g4xx.c

//! USB des STM32G474 als CDC-ACM Serienport (Kennung 0483:5740).
//!
//! Der G4 hat einen anderen USB-Block als F405 und AT32: Statt
//! `synopsys-usb-otg` wird `stm32-usbd` benutzt, der Endpunktspeicher
//! liegt fest im Packet-SRAM. Alles darüber bleibt wie in der Vorlage:
//! Pins, Takt und NVIC hier, die Puffer aus T-415 (`usb_ring`) im
//! STM32-Crate. `usbGenerateDisconnectPulse` entfällt: Nach dem
//! Block-Reset ist der Pull-up an D+ aus, der PC sieht das Trennen.

use crate::mmio::Mmio;
use crate::regs::{
    RCC_APB1ENR1, RCC_APB1RSTR1, RCC_APB1_USB, USB_EP0R, USB_EPR_CTR_RX, USB_ISTR, USB_ISTR_CTR,
    USB_ISTR_RESET, USB_ISTR_SUSP, USB_ISTR_WKUP,
};

/// Wartezeit in Takten zwischen „Paket da“ und dem Lesen seiner Länge.
///
/// Der Chip setzt `CTR_RX`, bevor die Länge im Endpunktspeicher steht. Wer
/// sofort liest, bekommt die Länge des vorigen Pakets. Gemessen am
/// BETAFPVG473; über 1 µs bis 252 MHz.
pub const RX_COUNT_DELAY: u32 = 300;

/// Was der Interrupt vor dem Aufruf der Bibliothek tun muss.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IrqAction {
    /// Nichts gemeldet: Bibliothek nicht aufrufen. Sonst könnte sie ein
    /// Paket sehen, das gerade erst eintrifft.
    Skip,
    /// Reset, Ruhe oder Aufwachen: sofort aufrufen.
    Poll,
    /// Übertragung fertig: erst `RX_COUNT_DELAY` warten.
    DelayThenPoll,
}

/// C: keine Entsprechung, das Original wartet nicht. `C-FIX(F-033)`.
pub fn irq_action(m: &impl Mmio) -> IrqAction {
    let istr = m.read(USB_ISTR);
    if istr & USB_ISTR_CTR != 0 {
        IrqAction::DelayThenPoll
    } else if istr & (USB_ISTR_RESET | USB_ISTR_SUSP | USB_ISTR_WKUP) != 0 {
        IrqAction::Poll
    } else {
        IrqAction::Skip
    }
}

/// Liegt an einem Datenendpunkt (1 bis 7) ein Paket vom PC?
pub fn rx_pending(m: &impl Mmio) -> bool {
    (1..8).any(|ep| m.read(USB_EP0R + 4 * ep) & USB_EPR_CTR_RX != 0)
}

/// Ein ganzes Paket, das stückweise abgeholt wird.
pub struct RxPacket {
    data: [u8; 64],
    start: usize,
    end: usize,
}

impl RxPacket {
    pub const fn new() -> Self {
        Self {
            data: [0; 64],
            start: 0,
            end: 0,
        }
    }

    /// Liefert den Rest des letzten Pakets, erst danach holt `fetch` ein
    /// neues. So bleibt in der Bibliothek nie ein Rest liegen, und sie wird
    /// nur gerufen, wenn die Länge schon sicher steht.
    pub fn read(&mut self, out: &mut [u8], fetch: impl FnOnce(&mut [u8; 64]) -> usize) -> usize {
        if self.start == self.end {
            self.start = 0;
            self.end = fetch(&mut self.data).min(self.data.len());
        }
        let rest = self.data.get(self.start..self.end).unwrap_or(&[]);
        let n = rest.len().min(out.len());
        for (to, from) in out.iter_mut().zip(rest) {
            *to = *from;
        }
        self.start += n;
        n
    }
}

impl Default for RxPacket {
    fn default() -> Self {
        Self::new()
    }
}

/// USB: Takt an, Block zurücksetzen.
///
/// C: `__HAL_RCC_USB_CLK_ENABLE()` in
/// src/platform/STM32/vcp_hal/usbd_conf_stm32g4xx.c:103; Takt und Reset
/// stehen in `RCC_APB1ENR1`/`RCC_APB1RSTR1` am selben Bit.
pub fn enable_usb(m: &impl Mmio) {
    m.modify(RCC_APB1ENR1, 0, RCC_APB1_USB);
    // Zurücklesen: Der Takt braucht zwei Zyklen, bevor USB annimmt.
    let _ = m.read(RCC_APB1ENR1);
    m.modify(RCC_APB1RSTR1, 0, RCC_APB1_USB);
    m.modify(RCC_APB1RSTR1, RCC_APB1_USB, 0);
}

#[cfg(all(feature = "stm32g474", target_os = "none"))]
use crate::gpio::{Gpio, Mode, USB_PINS};
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use crate::mmio::HwMmio;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use crate::regs::UID_BASE;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use crate::time::Stm32Clock;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use bf_hal_stm32::usb_ring::{pump, CdcPort, RingSerial, Shared};
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use bf_hal_stm32::usb_serial::serial_from_uid;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use core::cell::RefCell;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use cortex_m::interrupt::free;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use cortex_m::peripheral::NVIC;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use cortex_m::singleton;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use cortex_m::Peripherals;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use stm32_metapac::Interrupt;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use stm32_usbd::{MemoryAccess, UsbBus, UsbPeripheral};
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use usb_device::bus::UsbBusAllocator;
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use usb_device::prelude::{
    StringDescriptors, UsbDevice, UsbDeviceBuilder, UsbDeviceState, UsbVidPid,
};
#[cfg(all(feature = "stm32g474", target_os = "none"))]
use usbd_serial::{SerialPort, USB_CLASS_CDC};

/// C: Vorlage src/platform/STM32/serial_usb_vcp.c (`UsbSerial`).
#[cfg(all(feature = "stm32g474", target_os = "none"))]
pub type UsbSerial = RingSerial<Stm32Clock, fn()>;

/// USB-Block des STM32G474; Register und Endpunktspeicher liegen fest.
#[cfg(all(feature = "stm32g474", target_os = "none"))]
struct G4Usb;

#[cfg(all(feature = "stm32g474", target_os = "none"))]
type Bus = UsbBus<G4Usb>;

/// Lokaler Wrapper um `SerialPort`: `CdcPort` stammt aus `bf-hal-stm32`,
/// `SerialPort` aus `usbd-serial`, ein direkter `impl` verletzt die
/// Orphan-Regel (in der STM32-Vorlage ist `CdcPort` noch lokal).
#[cfg(all(feature = "stm32g474", target_os = "none"))]
struct Cdc {
    port: SerialPort<'static, Bus>,
    packet: RxPacket,
}

#[cfg(all(feature = "stm32g474", target_os = "none"))]
struct Hw {
    dev: UsbDevice<'static, Bus>,
    cdc: Cdc,
}

#[cfg(all(feature = "stm32g474", target_os = "none"))]
static HW: cortex_m::interrupt::Mutex<RefCell<Option<Hw>>> =
    cortex_m::interrupt::Mutex::new(RefCell::new(None));

#[cfg(all(feature = "stm32g474", target_os = "none"))]
static SHARED: Shared = Shared::new();

/// C: `USB`-Block in src/platform/STM32/vcp_hal/usbd_conf_stm32g4xx.c.
///
/// SAFETY: `G4Usb` beschreibt nur Registeradresse und Endpunktspeicher
/// des USB-Blocks; `enable` schaltet über `enable_usb` ein, die übrige
/// Hardware liegt in der Bibliothek.
#[cfg(all(feature = "stm32g474", target_os = "none"))]
unsafe impl UsbPeripheral for G4Usb {
    const REGISTERS: *const () = 0x4000_5C00 as *const ();
    const DP_PULL_UP_FEATURE: bool = true;
    const EP_MEMORY: *const () = 0x4000_6000 as *const ();
    const EP_MEMORY_SIZE: usize = 1024;
    const EP_MEMORY_ACCESS: MemoryAccess = MemoryAccess::Word16x2;

    /// C: src/platform/STM32/vcp_hal/usbd_conf_stm32g4xx.c:103
    /// (`__HAL_RCC_USB_CLK_ENABLE()`).
    fn enable() {
        free(|_| enable_usb(&HwMmio));
    }

    /// C: keine Entsprechung; die HAL wartet auf die Stabilisierung des
    /// Blocks, hier reicht ein kurzes Delay (mindestens 1 µs).
    fn startup_delay() {
        cortex_m::asm::delay(300);
    }
}

/// C: `HAL_PCD_MspInit` in src/platform/STM32/vcp_hal/usbd_conf_stm32g4xx.c:84-107
/// (Pins PA11/PA12, Takt, NVIC); Kennung und Texte wie in
/// src/platform/STM32/vcp_hal/usbd_desc.c:64-68 und
/// src/platform/STM32/serial_usb_vcp.c:245.
///
/// `usb_ok` false: `None`, ohne Registerzugriff. `usbGenerateDisconnectPulse`
/// wird nicht übernommen — nach dem Block-Reset ist der Pull-up an D+ aus,
/// der PC sieht das Trennen.
#[cfg(all(feature = "stm32g474", target_os = "none"))]
pub fn init(gpio: &Gpio<HwMmio>, usb_ok: bool, product: &'static str) -> Option<UsbSerial> {
    if !usb_ok {
        return None;
    }
    // Pins zuerst, dann das Gerüst; die Freigabe des Interrupts kommt
    // erst nach dem Befüllen von `HW`, damit kein IRQ auf einen
    // uninitialisierten Treiber trifft.
    for pin in USB_PINS {
        if gpio.configure(*pin, Mode::Alternate { af: 0 }).is_err() {
            return None;
        }
    }

    let bus = singleton!(: UsbBusAllocator<Bus> = UsbBus::new(G4Usb))?;
    let bus: &'static UsbBusAllocator<Bus> = bus;

    let cdc = Cdc {
        port: SerialPort::new(bus),
        packet: RxPacket::new(),
    };
    // Seriennummer aus der Chip-ID wie im Original
    // (src/platform/STM32/vcp_hal/usbd_desc.c:316-360).
    let id = [0, 4, 8].map(|offset| HwMmio.read(UID_BASE + offset));
    let serial = singleton!(: [u8; 12] = serial_from_uid(id))?;
    let serial: &'static str = core::str::from_utf8(serial).ok()?;
    let dev = UsbDeviceBuilder::new(bus, UsbVidPid(0x0483, 0x5740))
        .strings(&[StringDescriptors::default()
            .manufacturer("Betaflight")
            .product(product)
            .serial_number(serial)])
        .ok()?
        .device_class(USB_CLASS_CDC)
        .build();

    free(|cs| {
        *HW.borrow(cs).borrow_mut() = Some(Hw { dev, cdc });
    });

    // SAFETY: `set_priority`/`unmask` ändern nur NVIC-Register; `HW` ist
    // bereits befüllt, der Interrupt kann erst danach feuern.
    unsafe {
        let mut nvic = Peripherals::steal().NVIC;
        // C: HAL_NVIC_SetPriority(USB_LP_IRQn, 6, 0); auf vier Bits
        // umgesetzt: 6 << 4 = 0x60.
        nvic.set_priority(Interrupt::USB_LP, 0x60);
        NVIC::unmask(Interrupt::USB_LP);
    }

    Some(RingSerial::new(&SHARED, Stm32Clock, || {
        NVIC::pend(Interrupt::USB_LP)
    }))
}

/// C: `USB_LP_IRQHandler` in src/platform/STM32/vcp_hal/usbd_conf_stm32g4xx.c:68,
/// wie in der Vorlage (src/platform/STM32/serial_usb_vcp.c).
/// Der Handler läuft nur in `free`, weil `HW` und die Puffer nicht von
/// mehreren Prioritäten gleichzeitig gelesen werden dürfen. `pump` läuft
/// auch bei `poll == false`, sonst blieben ausstehende Bytes stecken.
#[cfg(all(feature = "stm32g474", target_os = "none"))]
pub fn on_irq() {
    free(|cs| {
        let mut binding = HW.borrow(cs).borrow_mut();
        let Some(hw) = binding.as_mut() else {
            return;
        };
        let action = irq_action(&HwMmio);
        if action == IrqAction::DelayThenPoll {
            cortex_m::asm::delay(RX_COUNT_DELAY);
        }
        if action != IrqAction::Skip {
            hw.dev.poll(&mut [&mut hw.cdc.port]);
        }
        pump(
            &SHARED,
            hw.dev.state() == UsbDeviceState::Configured,
            &mut hw.cdc,
        );
    });
}

#[cfg(all(feature = "stm32g474", target_os = "none"))]
impl CdcPort for Cdc {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        let port = &mut self.port;
        self.packet.read(buf, |data| {
            if !rx_pending(&HwMmio) {
                return 0;
            }
            cortex_m::asm::delay(RX_COUNT_DELAY);
            port.read(data).unwrap_or(0)
        })
    }

    fn write(&mut self, data: &[u8]) -> usize {
        self.port.write(data).unwrap_or(0)
    }

    fn flush(&mut self) -> bool {
        self.port.flush().is_ok()
    }
}
