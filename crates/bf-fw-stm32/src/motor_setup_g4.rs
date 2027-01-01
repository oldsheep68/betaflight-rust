// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/dshot_bitbang.c (Zweige für den G4)

//! Motorausgabe des G4 aus der Konfiguration. Den Weg über die Timerkanäle gibt es hier nicht: DShot läuft immer über
//! die GPIO-Ports (Bitbang), auch wenn `dshot_bitbang` ausgeschaltet ist.

use bf_config::gen_pg::MotorConfig;
use bf_config::pg::Config;
use bf_hal_g4::dshot_port::{DmaChannel, Pacer, Protocol, Setup, MAX_MOTORS, MAX_PORTS};

use crate::gyro_wiring::tag_to_pin;

/// Taktgeber in der Reihenfolge von C: Timer, Kanal ab 0, Kanal von DMA1. C: `bbTimerHardware` mit
/// `DEF_TIM(tim, chan, pin, out, dmaopt, upopt)`; die Optionen 0 bis 3 sind die Kanäle 1 bis 4 von DMA1.
const PACERS: [(u8, u8, u8); 8] = [
    (8, 0, 1),
    (8, 1, 2),
    (8, 2, 3),
    (8, 3, 4),
    (1, 0, 1),
    (1, 1, 2),
    (1, 2, 3),
    (1, 3, 4),
];

/// Nummer 0 bis 15 eines DMA-Kanals für Bitmasken belegter Kanäle
pub fn dma_index(dma: DmaChannel) -> u8 {
    (dma.controller.saturating_sub(1) & 1) * 8 + (dma.channel.saturating_sub(1) & 7)
}

/// `busy`: belegte Kanäle nach [`dma_index`]. `None`: analoges Protokoll oder Proshot, ein Motor ohne Pin, ein Pin
/// von USB oder Debug-Anschluss, kein Taktgeber frei.
///
/// C: `dshotBitbangDevInit`, `bbFindPacerTimer`
pub fn dshot(cfg: &Config, sysclk_hz: u32, count: usize, busy: u16) -> Option<Setup> {
    let m = cfg.get::<MotorConfig>();
    let protocol =
        Protocol::from_config(m.dev_motorProtocol).filter(|p| *p != Protocol::Proshot1000)?;
    let mut pins = [None; MAX_MOTORS];
    let mut pacers: [Option<Pacer>; MAX_PORTS] = [None; MAX_PORTS];
    let mut used = busy;
    for (i, slot) in pins.iter_mut().enumerate().take(count) {
        let reordered = *m.dev_motorOutputReordering.get(i)?;
        let pin = tag_to_pin(*m.dev_ioTags.get(usize::from(reordered))?)?;
        if pin.port == 0 && matches!(pin.num, 11..=14) {
            return None;
        }
        *slot = Some(pin);
        if pacers.iter().flatten().any(|p| p.port == pin.port) {
            continue;
        }
        let only = m.dev_useDshotBitbangedTimer;
        let free = pacers.iter_mut().find(|p| p.is_none())?;
        let &(tim, channel, dma) = PACERS.iter().find(|&&(tim, _, dma)| {
            let wanted = match only {
                1 => tim == 1,
                2 => tim == 8,
                _ => true,
            };
            wanted && used >> (dma - 1) & 1 == 0
        })?;
        used |= 1 << (dma - 1);
        *free = Some(Pacer {
            port: pin.port,
            tim,
            channel,
            // Timer laufen mit dem Systemtakt, die Busse sind ungeteilt. C: `timerClockFromInstance`
            clock_hz: sysclk_hz,
            dma: DmaChannel {
                controller: 1,
                channel: dma,
            },
        });
    }
    Some(Setup {
        pins,
        protocol,
        bidirectional: m.dev_useDshotTelemetry != 0,
        pacers,
    })
}
