// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/common/stm32/dshot_dpwm.h und src/platform/STM32/dma_stm32f4xx.c
//! Motorausgabe: Anschlüsse, Protokolle und Aufteilung auf Timer und DMA. Die Treiber stehen in `dshot_timer`,
//! `dshot_port` und `pwm_output`, die Zuordnung aus der Konfiguration macht `bf-fw-stm32`.

use crate::gpio::Pin;

/// C: `MAX_SUPPORTED_MOTORS`
pub const MAX_MOTORS: usize = 8;
/// C: `MAX_SUPPORTED_MOTOR_PORTS` (`src/platform/common/stm32/dshot_bitbang_impl.h:39`)
pub const MAX_PORTS: usize = 4;

/// DMA-Strom mit dem Kanal der Anforderung
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stream {
    /// 1 oder 2
    pub controller: u8,
    /// 0 bis 7
    pub stream: u8,
    /// CHSEL, 0 bis 7
    pub channel: u8,
}

impl Stream {
    fn block(self) -> u32 {
        if self.controller == 1 {
            0x4002_6000
        } else {
            0x4002_6400
        }
    }

    /// Adresse von SxCR; dahinter +4 NDTR, +8 PAR, +12 M0AR, +16 M1AR, +20 FCR
    pub fn registers(self) -> u32 {
        self.block() + 0x10 + u32::from(self.stream & 7) * 0x18
    }

    /// LISR oder HISR; 8 weiter liegt das Register zum Löschen
    pub fn status(self) -> u32 {
        self.block() + if self.stream < 4 { 0 } else { 4 }
    }

    /// Stelle der Merker im Statusregister. Ab dort: FEIF 0, DMEIF 2, TEIF 3, HTIF 4, TCIF 5
    pub fn shift(self) -> u32 {
        [0, 6, 16, 22]
            .get(usize::from(self.stream & 3))
            .copied()
            .unwrap_or(0)
    }

    /// Nummer 0 bis 15 für Bitmasken belegter Ströme
    pub fn index(self) -> u8 {
        (self.controller.saturating_sub(1) & 1) * 8 + (self.stream & 7)
    }

    /// Nummer des Interrupts im NVIC. C: `DMA1_Stream0_IRQn` und folgende
    pub fn irq(self) -> u8 {
        match (self.controller, self.stream & 7) {
            (1, 7) => 47,
            (1, s) => 11 + s,
            (_, s @ 0..=4) => 56 + s,
            (_, s) => 63 + s,
        }
    }
}

/// Ausgang eines Timers. C: `timerHardware_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub pin: Pin,
    /// 1 bis 14
    pub tim: u8,
    /// 0 bis 3 für CH1 bis CH4
    pub channel: u8,
    /// CHxN statt CHx. C: `TIMER_OUTPUT_N_CHANNEL`
    pub complementary: bool,
    /// Nach der Hardware und `motorInversion`, ohne die Umkehr für Telemetrie. C: `TIMER_OUTPUT_INVERTED`
    pub inverted: bool,
    pub af: u8,
    /// Takt des Timers in Hz
    pub clock_hz: u32,
    /// Strom des Kanals
    pub stream: Option<Stream>,
    /// Strom des Überlaufereignisses, für den Burst
    pub update: Option<Stream>,
}

/// Erste Adresse der Register eines Timers, 0 für eine unbekannte Nummer
pub const fn timer_base(tim: u8) -> u32 {
    match tim {
        1 => 0x4001_0000,
        2..=7 => 0x4000_0000 + (tim as u32 - 2) * 0x400,
        8 => 0x4001_0400,
        9..=11 => 0x4001_4000 + (tim as u32 - 9) * 0x400,
        12..=14 => 0x4000_1800 + (tim as u32 - 12) * 0x400,
        _ => 0,
    }
}

/// Digitale Protokolle. C: `motorProtocolTypes_e` 5 bis 8
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Dshot150,
    Dshot300,
    Dshot600,
    Proshot1000,
}

impl Protocol {
    /// `None`: analog oder unbekannt
    pub fn from_config(v: u8) -> Option<Self> {
        Some(match v {
            5 => Self::Dshot150,
            6 => Self::Dshot300,
            7 => Self::Dshot600,
            8 => Self::Proshot1000,
            _ => return None,
        })
    }

    /// Takt des Zählers. C: `getDshotHz`
    pub const fn counter_hz(self) -> u32 {
        match self {
            Self::Dshot150 => 3_000_000,
            Self::Dshot300 => 6_000_000,
            Self::Dshot600 => 12_000_000,
            Self::Proshot1000 => 24_000_000,
        }
    }

    /// Takte je Bit, bei Proshot je Zeichen zu 4 Bit. C: `MOTOR_BITLENGTH`, `MOTOR_NIBBLE_LENGTH_PROSHOT`
    pub const fn period(self) -> u32 {
        match self {
            Self::Proshot1000 => 96,
            _ => 20,
        }
    }

    /// Bits je Sekunde. C: `MOTOR_DSHOT600_SYMBOL_RATE` usw.
    pub const fn bit_rate(self) -> u32 {
        self.counter_hz() / 20
    }
}

/// Timer, der die Pins eines Ports taktet. C: `bbPort_t` mit `bbTimerHardware`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pacer {
    /// 0 = GPIOA
    pub port: u8,
    /// 1 oder 8
    pub tim: u8,
    /// 0 bis 3
    pub channel: u8,
    pub clock_hz: u32,
    pub stream: Stream,
}

/// Wie die Bits auf die Leitung kommen
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Ein DMA-Strom je Motor schreibt CCRx
    Channels,
    /// Ein DMA-Strom je Timer schreibt alle vier CCRx. C: `useBurstDshot`
    Burst,
    /// Ein DMA-Strom je GPIO-Port schreibt BSRR. C: Bitbang
    Port,
}

/// Vollständige Aufteilung für ein digitales Protokoll
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    /// Reihenfolge der Motoren, nach `motorOutputReordering`
    pub lines: [Option<Line>; MAX_MOTORS],
    pub mode: Mode,
    pub protocol: Protocol,
    /// Der Regler antwortet auf derselben Leitung
    pub bidirectional: bool,
    /// Nur bei `Mode::Port`, in der Reihenfolge, in der die Ports bei den Motoren vorkommen
    pub pacers: [Option<Pacer>; MAX_PORTS],
}
