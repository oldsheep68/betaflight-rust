// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/serial_uart.c und src/platform/common/stm32/serial_uart_hw.c

//! Serielle Schnittstellen der Firmware: Pins und Interrupts um [`bf_hal_stm32::uart`].

use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_stm32::gpio::{Mode, Pin, Pull, SerialPad};
use bf_hal_stm32::mmio::HwMmio;
use bf_hal_stm32::time::Stm32Clock;
use cortex_m::peripheral::NVIC;
use stm32_metapac::Interrupt;

use crate::hal::{self, uart_info as info, Gpio, Uart, UartBuffers as Buffers, UARTS};
use crate::uart::{Options, UartWiring};

/// Bricht `write_all` ab, wenn so lange kein Platz frei wird. Bei 9600 Baud vergehen je Byte 1 ms.
const STALL_US: u32 = 50_000;

static BUFFERS: [Buffers; UARTS] = [const { Buffers::new() }; UARTS];

const fn port(id: u8) -> Uart<'static, HwMmio> {
    match info(id) {
        Some(info) => Uart::new(HwMmio, info, &BUFFERS[id as usize - 1]),
        None => panic!("Schnittstelle fehlt"),
    }
}

#[cfg(feature = "stm32f4")]
static PORTS: [Uart<'static, HwMmio>; UARTS] =
    [port(1), port(2), port(3), port(4), port(5), port(6)];
#[cfg(feature = "stm32g474")]
static PORTS: [Uart<'static, HwMmio>; UARTS] = [port(1), port(2), port(3), port(4), port(5)];

fn interrupt(id: u8) -> Option<Interrupt> {
    Some(match id {
        1 => Interrupt::USART1,
        2 => Interrupt::USART2,
        #[cfg(not(feature = "stm32f411"))]
        3 => Interrupt::USART3,
        #[cfg(not(feature = "stm32f411"))]
        4 => Interrupt::UART4,
        #[cfg(not(feature = "stm32f411"))]
        5 => Interrupt::UART5,
        #[cfg(feature = "stm32f4")]
        6 => Interrupt::USART6,
        _ => return None,
    })
}

/// Interrupt der Schnittstelle `id`
pub fn on_irq(id: u8) {
    if let Some(uart) = PORTS.get(usize::from(id).wrapping_sub(1)) {
        uart.on_irq(Stm32Clock.micros());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TxPin {
    /// Wird nicht beobachtet. C: `TX_PIN_IGNORE`
    Ignore,
    /// Sendet. C: `TX_PIN_ACTIVE`
    Active,
    /// Eingang: Zieht die Gegenseite ihn auf low, hat sie keinen Strom. C: `TX_PIN_MONITOR`
    Monitor,
}

/// Eine geöffnete Schnittstelle
pub struct UartHw<'a> {
    gpio: &'a Gpio,
    wiring: UartWiring,
    uart: &'static Uart<'static, HwMmio>,
    irq: Interrupt,
    options: Options,
    pclk_hz: u32,
    tx_pin: TxPin,
    gave_up: bool,
}

impl<'a> UartHw<'a> {
    /// `None`: Schnittstelle fehlt am Chip oder die Baudrate ist nicht möglich. C: `uartOpen`
    pub fn open(
        gpio: &'a Gpio,
        wiring: UartWiring,
        options: Options,
        sysclk_hz: u32,
    ) -> Option<Self> {
        let info = info(wiring.id)?;
        let mut port = Self {
            gpio,
            wiring,
            uart: PORTS.get(usize::from(wiring.id).checked_sub(1)?)?,
            irq: interrupt(wiring.id)?,
            options: options.sanitized(&wiring),
            pclk_hz: hal::uart_clock_hz(sysclk_hz, info.apb2),
            tx_pin: TxPin::Ignore,
            gave_up: false,
        };
        port.configure().then_some(port)
    }

    /// C: `serialUART` und `uartReconfigure`
    fn configure(&mut self) -> bool {
        NVIC::mask(self.irq);
        cortex_m::asm::dsb();
        cortex_m::asm::isb();
        let line = self.options.line;
        let settings = hal::line_settings(line, self.options.inverted);
        if !self.uart.start(self.pclk_hz, &settings) {
            return false;
        }
        if let Some(pin) = self.wiring.inverter {
            let high = self.options.inverted;
            let _ = self.gpio.configure(pin, Mode::Output { high });
        }
        let pad = self.options.pad(&self.wiring);
        self.tx_pin = TxPin::Ignore;
        if self.options.single_wire(&self.wiring) {
            self.set_pin(self.wiring.tx, pad);
        } else {
            if line.tx {
                if self.options.check_tx {
                    self.uart.enable_transmitter(false);
                    self.watch_pin();
                } else {
                    self.set_pin(self.wiring.tx, pad);
                }
            }
            if line.rx {
                self.set_pin(self.wiring.rx, pad);
            }
        }
        // C: NVIC_PRIO_SERIALUART1 (1,1), sonst (1,2); vier Bits, der Gyro mit 0 geht vor.
        let priority = if self.wiring.id == 1 { 0x50 } else { 0x60 };
        // SAFETY: Nur Register des NVIC. Der Handler benutzt allein `PORTS`, und dort nur, was für ihn vorgesehen ist.
        unsafe {
            cortex_m::Peripherals::steal()
                .NVIC
                .set_priority(self.irq, priority);
            NVIC::unmask(self.irq);
        }
        true
    }

    fn set_pin(&self, pin: Option<Pin>, pad: SerialPad) {
        if let Some(pin) = pin {
            let _ = self
                .gpio
                .configure_serial(pin, hal::uart_af(self.wiring.id), pad);
        }
    }

    /// Register der Schnittstelle ändern, während ihr Interrupt ruht.
    fn masked<R>(&self, f: impl FnOnce(&Uart<'static, HwMmio>) -> R) -> R {
        NVIC::mask(self.irq);
        cortex_m::asm::dsb();
        cortex_m::asm::isb();
        let result = f(self.uart);
        // SAFETY: `configure` hat den Interrupt freigegeben, sonst gäbe es `self` nicht.
        unsafe { NVIC::unmask(self.irq) };
        result
    }

    /// TX beobachten; der Sender muss schon aus sein. C: `uartTxMonitor`
    fn watch_pin(&mut self) {
        self.set_pin(
            self.wiring.tx,
            SerialPad {
                open_drain: false,
                pull: Pull::Up,
                input: true,
            },
        );
        self.tx_pin = TxPin::Monitor;
    }

    /// `false`: TX ist unbrauchbar oder die Gegenseite hat keinen Strom. C: `uartCanWrite`, `checkUsartTxOutput`
    fn may_send(&mut self) -> bool {
        if !self.options.line.tx {
            return false;
        }
        if self.tx_pin == TxPin::Monitor {
            if self.wiring.tx.map(|pin| self.gpio.read(pin)) != Some(Ok(true)) {
                return false;
            }
            self.set_pin(self.wiring.tx, self.options.pad(&self.wiring));
            self.masked(|uart| uart.enable_transmitter(true));
            self.tx_pin = TxPin::Active;
        }
        true
    }

    /// In jedem Durchlauf der Hauptschleife. Nach dem letzten Byte wird TX wieder beobachtet; C macht das im Interrupt.
    pub fn service(&mut self) {
        if self.tx_pin == TxPin::Active && self.uart.tx_complete() {
            self.masked(|uart| uart.enable_transmitter(false));
            self.watch_pin();
        }
    }

    /// Neue Baudrate; verwirft wartende Bytes. C: `uartSetBaudRate`
    pub fn set_baud(&mut self, baud: u32) -> bool {
        self.options.line.baud = baud;
        self.configure()
    }

    /// Nächstes Byte und wann es eintraf, für Empfängerprotokolle mit Zeitabstand
    pub fn read_timed(&mut self) -> Option<(u8, u32)> {
        self.uart.read(Stm32Clock.micros())
    }

    /// Verlorene Bytes seit dem Start der Firmware
    pub fn lost(&self) -> u32 {
        self.uart.lost()
    }

    /// Bits je Sekunde, die der gerundete Teiler wirklich ergibt
    pub fn line_hz(&self) -> u32 {
        bf_hal_stm32::uart::divider(self.pclk_hz, self.options.line.baud)
            .and_then(|d| self.pclk_hz.checked_div(d))
            .unwrap_or(0)
    }
}

impl Serial for UartHw<'_> {
    fn read(&mut self) -> Option<u8> {
        self.read_timed().map(|(byte, _)| byte)
    }

    fn available(&self) -> usize {
        self.uart.available()
    }

    /// Kann nichts gesendet werden, gelten die Bytes als angenommen und sind verloren, wie in C.
    fn write(&mut self, data: &[u8]) -> usize {
        if !self.may_send() {
            return data.len();
        }
        let n = self.uart.queue(data);
        self.masked(|uart| uart.kick());
        n
    }

    fn write_all(&mut self, data: &[u8]) {
        let mut rest = data;
        let mut since = Stm32Clock.micros();
        while !rest.is_empty() {
            let n = self.write(rest);
            rest = rest.get(n..).unwrap_or(&[]);
            if n > 0 {
                since = Stm32Clock.micros();
                self.gave_up = false;
            } else if self.gave_up || Stm32Clock.micros().wrapping_sub(since) >= STALL_US {
                self.gave_up = true;
                return;
            }
        }
    }

    fn tx_free(&self) -> usize {
        self.uart.tx_free()
    }

    fn is_drained(&self) -> bool {
        self.uart.tx_empty()
    }

    fn is_connected(&self) -> bool {
        true
    }

    fn set_baud(&mut self, baud: u32) {
        UartHw::set_baud(self, baud);
    }
}

/// Selbsttest: Jede Schnittstelle sendet im Eindrahtbetrieb und hört sich selbst zu. Mit `wire` sendet sie an TX und
/// hört an RX; ohne Brücke zwischen beiden Pins fehlen dann alle Bytes. Hält die Hauptschleife
/// bis zu 0,5 s je Schnittstelle an. An den TX-Pins darf nichts hängen, was auf Zeichen reagiert.
#[cfg(feature = "pilot-diag")]
pub fn self_test(
    gpio: &Gpio,
    wiring: UartWiring,
    sysclk_hz: u32,
    wire: bool,
) -> Option<bf_core::app::UartDiag> {
    use crate::uart::{deviation_permille, test_byte, TEST_RUNS};

    let mut result = bf_core::app::UartDiag::default();
    let mut options = Options::new(0);
    (options.line.half_duplex, options.push_pull) = (!wire, !wire);
    for (run, (baud, bytes, sbus)) in TEST_RUNS.into_iter().enumerate() {
        options.line.baud = baud;
        (options.line.even_parity, options.line.two_stop_bits) = (sbus, sbus);
        let mut port = UartHw::open(gpio, wiring, options, sysclk_hz)?;
        let lost = port.lost();
        let mut data = [0u8; 1200];
        for (i, byte) in data.iter_mut().enumerate() {
            *byte = test_byte(run, i);
        }
        let start = Stm32Clock.micros();
        port.write_all(data.get(..bytes)?);
        let (mut first, mut last, mut count) = (0, 0, 0);
        while count < bytes && Stm32Clock.micros().wrapping_sub(start) < 100_000 {
            let Some((byte, at)) = port.read_timed() else {
                continue;
            };
            if count == 0 {
                first = at;
            }
            last = at;
            result.wrong += u32::from(byte != test_byte(run, count));
            count += 1;
        }
        result.bytes += count as u32;
        result.missing += (bytes - count) as u32;
        result.lost += port.lost().wrapping_sub(lost);
        let off = deviation_permille(
            last.wrapping_sub(first),
            count.saturating_sub(1) as u32,
            options.frame_bits(),
            port.line_hz(),
        );
        result.off_permille = result.off_permille.max(off);
    }
    // Danach ruht die Schnittstelle wieder: Pins als Eingänge
    NVIC::mask(interrupt(wiring.id)?);
    for pin in [wiring.tx, wiring.rx].into_iter().flatten() {
        let _ = gpio.configure(pin, Mode::Input);
    }
    Some(result)
}
