// SPDX-License-Identifier: GPL-3.0-or-later

//! Chipauswahl: gleiche Namen für die Treiber des F4 (`bf-hal-stm32`) und des G4 (`bf-hal-g4`). Die übrigen Module
//! benutzen nur diese Namen, soweit sich die Chips unterscheiden. Am PC gilt der F405.

#[cfg(not(feature = "stm32g474"))]
pub use f4::*;
#[cfg(feature = "stm32g474")]
pub use g4::*;

#[cfg(not(feature = "stm32g474"))]
mod f4 {
    use bf_hal_stm32::chip::CHIP;
    pub use bf_hal_stm32::gpio::Gpio;
    use bf_hal_stm32::gpio::Pin;
    pub use bf_hal_stm32::uart::{
        info as uart_info, Buffers as UartBuffers, Settings, Uart, UARTS,
    };

    /// `true`: `pin` kann TX (`tx`) oder RX von Schnittstelle `id` sein.
    pub fn has_pin(id: u8, pin: Pin, tx: bool) -> bool {
        bf_hal_stm32::uart::has_pin(CHIP, id, pin, tx)
    }

    /// Alternativfunktion der Pins einer Schnittstelle
    pub fn uart_af(id: u8) -> u8 {
        uart_info(id).map_or(0, |info| info.af)
    }

    /// Angaben für den Treiber; umgekehrte Pegel macht auf dem F4 ein Inverter auf dem Board.
    pub fn line_settings(line: Settings, _inverted: bool) -> Settings {
        line
    }

    #[cfg(feature = "stm32f4")]
    pub use hw::*;

    #[cfg(feature = "stm32f4")]
    mod hw {
        use super::{Gpio, CHIP};
        pub use bf_hal_stm32::boot;
        use bf_hal_stm32::chip::device_id;
        use bf_hal_stm32::clock;
        pub use bf_hal_stm32::clock::Clocks;
        use bf_hal_stm32::exti::{Edge, Exti, HwExti};
        use bf_hal_stm32::flash::{ConfigFlash, HwFlashRegs};
        use bf_hal_stm32::gpio::Pin;
        pub use bf_hal_stm32::spi::{enable_spi1, HwSpi1 as Spi1Regs};
        use bf_hal_stm32::spi::{enable_spi2, enable_spi3};
        pub use bf_hal_stm32::usb::UsbSerial;
        use stm32_metapac::Interrupt;

        /// Konfigurationsspeicher
        pub type ConfigStorage = ConfigFlash<HwFlashRegs>;
        /// Erste Adresse der UID. C: `U_ID_0` (target.h)
        pub const UID_BASE: u32 = 0x1FFF_7A10;
        /// Interrupt am Ende einer Gyro-Übertragung
        pub const GYRO_DMA_IRQ: Interrupt = Interrupt::DMA2_STREAM2;

        pub fn new_gpio(allowed: &'static [Pin]) -> Gpio {
            Gpio::new(allowed)
        }
        pub fn config_storage() -> ConfigStorage {
            ConfigFlash::new(HwFlashRegs)
        }
        pub fn init_persistent() {
            bf_hal_stm32::persistent::init();
        }
        /// `false`: Diese Firmware gehört auf einen anderen Chip.
        pub fn chip_ok() -> bool {
            CHIP.accepts(device_id())
        }
        pub fn init_clock(hse_mhz: u32) -> Clocks {
            let level =
                bf_hal_stm32::persistent::read(bf_hal_stm32::persistent::Obj::OverclockLevel);
            clock::init(hse_mhz, level)
        }
        /// Neustart, wenn `cpu_overclock` einen anderen Takt verlangt als den laufenden
        pub fn reboot_for_clock(level: u8) {
            clock::reboot_for_level(level);
        }
        pub fn init_usb(gpio: &Gpio, clocks: &Clocks, product: &'static str) -> Option<UsbSerial> {
            bf_hal_stm32::usb::init(gpio, clocks.sysclk_hz, product)
        }
        /// Takt des Busses, an dem eine Schnittstelle hängt
        pub fn uart_clock_hz(sysclk_hz: u32, apb2: bool) -> u32 {
            sysclk_hz / u32::from(if apb2 { CHIP.ppre2_div } else { CHIP.ppre1_div })
        }
        /// Takt von SPI 1 bis 3. C: `spiCalculateDivider` (bus_spi_hw.c:163)
        pub fn spi_clock_hz(bus: u8, sysclk_hz: u32) -> u32 {
            bf_hal_stm32::spi::bus_clock(CHIP, bus, sysclk_hz)
        }
        pub fn spi1_regs() -> Spi1Regs {
            Spi1Regs
        }
        /// Takt von SPI2 oder SPI3
        pub fn enable_spi23(bus: u8) {
            if bus == 2 {
                enable_spi2();
            } else {
                enable_spi3();
            }
        }
        pub fn exti() -> Exti<HwExti> {
            Exti { regs: HwExti }
        }
        /// Leitung des Gyros auf steigende Flanke
        pub fn configure_gyro_exti(pin: Pin) -> bool {
            bf_hal_stm32::exti::enable_syscfg();
            exti().configure(pin, Edge::Rising)
        }
        /// Takt des DMA, der den Gyro liest
        pub fn enable_gyro_dma() {
            bf_hal_stm32::spi_dma::enable_dma2();
        }
    }
}

#[cfg(feature = "stm32g474")]
mod g4 {
    use bf_hal_g4::clock;
    pub use bf_hal_g4::clock::Clocks;
    use bf_hal_g4::exti::{configure, Edge, Exti, G4Exti};
    use bf_hal_g4::flash::{ConfigFlash, HwFlashMemory};
    use bf_hal_g4::gpio::Pin;
    use bf_hal_g4::mmio::{HwMmio, Mmio};
    use bf_hal_g4::spi::G4Spi;
    use bf_hal_g4::spi_dma::SpiDma;
    use bf_hal_g4::time::Stm32Clock;
    pub use bf_hal_g4::uart::{info as uart_info, Buffers as UartBuffers, Uart, UARTS};
    pub use bf_hal_g4::usb::UsbSerial;
    pub use bf_hal_g4::{boot, regs::UID_BASE};
    pub use bf_hal_stm32::uart::Settings;
    use stm32_metapac::Interrupt;

    pub type Gpio = bf_hal_g4::gpio::Gpio<HwMmio>;
    pub type ConfigStorage = ConfigFlash<HwMmio, Stm32Clock, HwFlashMemory>;
    pub type Spi1Regs = G4Spi<HwMmio, Stm32Clock>;
    /// DMA2 Kanal 6. C: `SPI1_RX_DMA_OPT 13`
    pub const GYRO_DMA_IRQ: Interrupt = Interrupt::DMA2_CHANNEL6;
    /// C: `DBGMCU_IDCODE`, am BETAFPVG473 gelesen: 0x469 (Q-04)
    const DBGMCU_IDCODE: u32 = 0xE004_2000;
    const DEV_ID: u32 = 0x469;

    pub fn has_pin(id: u8, pin: Pin, tx: bool) -> bool {
        bf_hal_g4::uart::pin_af(id, pin, tx).is_some()
    }

    /// Alle Pins einer Schnittstelle haben dieselbe Alternativfunktion. C: `uartHardware` (serial_uart_stm32g4xx.c:78)
    pub fn uart_af(id: u8) -> u8 {
        if id >= 4 {
            5
        } else {
            7
        }
    }

    /// Der G4 kehrt die Pegel selbst um. C: `usartConfigurePinInversion`
    pub fn line_settings(line: Settings, inverted: bool) -> bf_hal_g4::uart::Settings {
        bf_hal_g4::uart::Settings {
            baud: line.baud,
            rx: line.rx,
            tx: line.tx,
            two_stop_bits: line.two_stop_bits,
            even_parity: line.even_parity,
            half_duplex: line.half_duplex,
            invert: inverted,
            swap: false,
        }
    }

    pub fn new_gpio(allowed: &'static [Pin]) -> Gpio {
        Gpio::new(HwMmio, allowed)
    }
    pub fn config_storage() -> ConfigStorage {
        ConfigFlash::new(HwMmio, Stm32Clock, HwFlashMemory)
    }
    pub fn init_persistent() {
        bf_hal_g4::persistent::init(&HwMmio);
    }
    pub fn chip_ok() -> bool {
        HwMmio.read(DBGMCU_IDCODE) & 0xFFF == DEV_ID
    }
    pub fn init_clock(hse_mhz: u32) -> Clocks {
        clock::init(&HwMmio, hse_mhz, 0)
    }
    /// Höhere Takte sind auf dem G4 noch nicht umgesetzt.
    pub fn reboot_for_clock(_level: u8) {}
    pub fn init_usb(gpio: &Gpio, clocks: &Clocks, product: &'static str) -> Option<UsbSerial> {
        bf_hal_g4::usb::init(gpio, clocks.usb_ok, product)
    }
    /// Beide Busse laufen ungeteilt mit dem Systemtakt.
    pub fn uart_clock_hz(sysclk_hz: u32, _apb2: bool) -> u32 {
        sysclk_hz
    }
    pub fn spi_clock_hz(_bus: u8, sysclk_hz: u32) -> u32 {
        sysclk_hz
    }
    pub fn enable_spi1() {
        bf_hal_g4::spi::enable_spi1(&HwMmio);
    }
    pub fn spi1_regs() -> Spi1Regs {
        G4Spi::new(HwMmio, Stm32Clock, 1)
    }
    pub fn enable_spi23(bus: u8) {
        bf_hal_g4::spi::enable_spi23(&HwMmio, bus);
    }
    pub fn exti() -> Exti<G4Exti<HwMmio>> {
        Exti {
            regs: G4Exti(HwMmio),
        }
    }
    pub fn configure_gyro_exti(pin: Pin) -> bool {
        bf_hal_g4::exti::enable_syscfg(&HwMmio);
        configure(&exti(), pin, Edge::Rising)
    }
    pub fn enable_gyro_dma() {
        SpiDma { m: HwMmio }.init();
    }
}
