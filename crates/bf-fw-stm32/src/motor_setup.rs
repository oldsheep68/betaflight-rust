// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/timer_common.c,
// src/platform/STM32/dma_reqmap_mcu.c, src/platform/common/stm32/dshot_dpwm.c,
// src/platform/STM32/dshot_bitbang.c und src/platform/common/stm32/dshot_bitbang_shared.c
//! Zuordnung der Motorausgabe aus der Konfiguration zu Timer und DMA.
//! Die Tabellen `TIMER_HW` und `TIMER_DMA` stammen aus dem F405-Build; auf dem
//! F411 fehlen die Zeilen in den `#if !defined(STM32F411xE)`-Blöcken von
//! `fullTimerHardware`, sie zählen dort nicht mit.

use bf_config::gen_pg::{MotorConfig, TimerIOConfig};
use bf_config::gen_tables::{TimerHw, TIMER_DMA, TIMER_HW};
use bf_config::pg::Config;
use bf_hal_stm32::gpio::Pin;
use bf_hal_stm32::motor::{Line, Mode, Pacer, Protocol, Setup, Stream, MAX_MOTORS, MAX_PORTS};

/// Chip-Familie. C: `STM32F405xx` und `STM32F411xE`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family {
    F405,
    F411,
}

/// C: `TIMER_OUTPUT_INVERTED` (`src/main/drivers/timer.h`): Bit 0 der Ausgabe.
const OUTPUT_INVERTED: u8 = 1;
/// C: `TIMER_OUTPUT_N_CHANNEL`: Bit 1 der Ausgabe.
const OUTPUT_N_CHANNEL: u8 = 2;

/// Ob es die Tabellenzeile auf der Familie gibt. C: die
/// `#if !defined(STM32F411xE)`-Blöcke in `fullTimerHardware`
/// (`src/platform/STM32/timer_stm32f4xx.c:60`): auf dem F411 fehlen alle
/// TIM8-, TIM12-, TIM13- und TIM14-Zeilen sowie TIM10 an PF6 und TIM11 an PF7,
/// weil Port F dort nicht herausgeführt ist.
fn timer_exists(family: Family, tim: u8, tag: u8) -> bool {
    match family {
        Family::F405 => true,
        Family::F411 => {
            !matches!(tim, 8 | 12 | 13 | 14) && !matches!((tim, tag), (10, 0x66) | (11, 0x67))
        }
    }
}

/// C: `timerGetByTagAndIndex` (`src/main/drivers/timer_common.c:46`).
/// `index` ab 1: der `index`-te Eintrag in `TIMER_HW` mit diesem `tag`,
/// Reihenfolge der Tabelle beibehalten. Auf dem F411 zählen die Zeilen, die
/// es dort nicht gibt, vor dem Abzählen nicht mit.
fn timer_hw(family: Family, tag: u8, index: u8) -> Option<&'static TimerHw> {
    if tag == 0 || index == 0 {
        return None;
    }
    let mut seen = 0u8;
    for entry in TIMER_HW.iter() {
        if entry.tag == tag && timer_exists(family, entry.tim, entry.tag) {
            seen = seen.wrapping_add(1);
            if seen == index {
                return Some(entry);
            }
        }
    }
    None
}

/// Erstes `timerIOConfig`-Element mit diesem `tag`: (`index`, `dmaopt`).
/// C: `timerGetConfiguredByTag` und `dmaoptByTag`
/// (`src/platform/STM32/dma_reqmap_mcu.c:1138`), beide nehmen das erste Element.
fn io_config(cfg: &Config, tag: u8) -> Option<(u8, i8)> {
    for i in 0..cfg.count::<TimerIOConfig>() {
        let entry = cfg.get_at::<TimerIOConfig>(i);
        if entry.ioTag == tag {
            return Some((entry.index, entry.dmaopt));
        }
    }
    None
}

/// Takt des Timers in Hz. C: `timerClockFromInstance`
/// (`src/platform/STM32/timer_stm32f4xx.c:226`): auf dem F411 immer der
/// Systemtakt, sonst TIM1, 8, 9, 10, 11 Systemtakt, die übrigen die Hälfte.
fn timer_clock(family: Family, sysclk_hz: u32, tim: u8) -> u32 {
    match family {
        Family::F411 => sysclk_hz,
        Family::F405 => match tim {
            1 | 8 | 9 | 10 | 11 => sysclk_hz,
            _ => sysclk_hz / 2,
        },
    }
}

/// Strom aus einem Code der Tabelle. C: `DMA(controller, stream, channel)` in
/// `src/platform/STM32/dma_reqmap_mcu.c`: Controller << 12 | Strom << 8 | Kanal,
/// 0 = Option fehlt.
fn stream_from_code(code: u16) -> Option<Stream> {
    if code == 0 {
        return None;
    }
    Some(Stream {
        controller: (code >> 12) as u8,
        stream: ((code >> 8) & 0xF) as u8,
        channel: (code & 0xF) as u8,
    })
}

/// Strom des Kanals. C: `dmaGetChannelSpecByTimerValue`
/// (`src/platform/STM32/dma_reqmap_mcu.c:1150`): Zeile mit `tim` und `channel`,
/// Option `dmaopt` (0 bis 2, `MAX_TIMER_DMA_OPTIONS` = 3); fehlt die Option
/// oder ist ihr Code 0, gibt es keinen Strom.
fn channel_stream(tim: u8, channel: u8, dmaopt: i8) -> Option<Stream> {
    if !(0..3).contains(&dmaopt) {
        return None;
    }
    for row in TIMER_DMA.iter() {
        if row.tim == tim && row.channel == channel {
            if let Some(&code) = row.codes.get(dmaopt as usize) {
                if let Some(stream) = stream_from_code(code) {
                    return Some(stream);
                }
            }
        }
    }
    None
}

/// Strom des Überlaufereignisses, für den Burst. C: `dmaTimUPRef` aus
/// `DEF_TIM_DMA__BTCH_TIMx_UP` (`src/platform/STM32/timer_def.h:237`);
/// TIM9 bis TIM14 haben keinen.
fn update_stream(tim: u8) -> Option<Stream> {
    let (controller, stream, channel) = match tim {
        1 => (2, 5, 6),
        2 => (1, 7, 3),
        3 => (1, 2, 5),
        4 => (1, 6, 2),
        5 => (1, 0, 6),
        8 => (2, 1, 7),
        _ => return None,
    };
    Some(Stream {
        controller,
        stream,
        channel,
    })
}

/// Ausgang eines Pins nach timerIOConfig, ohne `motorInversion`.
/// C: `timerGetConfiguredByTag` (`src/main/drivers/timer_common.c:63`),
/// `dmaGetChannelSpecByTimer` (`src/platform/STM32/dma_reqmap_mcu.c:1174`)
/// und `dmaTimUPRef`.
pub fn line(cfg: &Config, family: Family, sysclk_hz: u32, tag: u8) -> Option<Line> {
    let (index, dmaopt) = io_config(cfg, tag)?;
    let hw = timer_hw(family, tag, index)?;
    Some(Line {
        pin: Pin {
            port: (tag >> 4).saturating_sub(1),
            num: tag & 15,
        },
        tim: hw.tim,
        channel: hw.channel / 4,
        complementary: hw.output & OUTPUT_N_CHANNEL != 0,
        inverted: hw.output & OUTPUT_INVERTED != 0,
        af: hw.af,
        clock_hz: timer_clock(family, sysclk_hz, hw.tim),
        stream: channel_stream(hw.tim, hw.channel, dmaopt),
        update: update_stream(hw.tim),
    })
}

/// Motoren in der Reihenfolge von `motorOutputReordering`, mit `motorInversion`.
/// `None`: Ein Pin hat keinen Timer oder gehört USB oder dem Debug-Anschluss. C: `dshotPwmDevInit`
/// (`src/platform/common/stm32/dshot_dpwm.c:164`) und `dshotBitbangDevInit`
/// (`src/platform/STM32/dshot_bitbang.c:854`).
pub fn motor_lines(
    cfg: &Config,
    family: Family,
    sysclk_hz: u32,
    count: usize,
) -> Option<[Option<Line>; MAX_MOTORS]> {
    let m = cfg.get::<MotorConfig>();
    let mut lines = [None; MAX_MOTORS];
    for (i, slot) in lines.iter_mut().enumerate().take(count.min(MAX_MOTORS)) {
        let reordered = *m.dev_motorOutputReordering.get(i)?;
        let tag = *m.dev_ioTags.get(usize::from(reordered))?;
        let mut found = line(cfg, family, sysclk_hz, tag)?;
        // PA11 bis PA14 sind USB und SWD. C verhindert das nur, solange ein anderer Baustein sie schon belegt hat.
        if found.pin.port == 0 && matches!(found.pin.num, 11..=14) {
            return None;
        }
        // C: `motorConfig->motorInversion ? timerHardware->output ^ TIMER_OUTPUT_INVERTED
        // : timerHardware->output`
        if m.dev_motorInversion != 0 {
            found.inverted = !found.inverted;
        }
        *slot = Some(found);
    }
    Some(lines)
}

/// C: `bbTimerHardware` (`src/platform/STM32/dshot_bitbang.c:100`): Timer,
/// Kanal (0, 4, 8, 12 für CH1 bis CH4) und DMA-Option des Eintrags
/// (`DEF_TIM(tim, chan, pin, out, dmaopt)`). Auf dem F411 fehlen die
/// TIM8-Zeilen (`#if !defined(STM32F411xE)`).
const BB_TIMER_HARDWARE_F405: &[(u8, u8, i8)] = &[
    (8, 0, 1),
    (8, 4, 1),
    (8, 8, 1),
    (8, 12, 0),
    (1, 0, 1),
    (1, 0, 2),
    (1, 4, 1),
    (1, 8, 1),
    (1, 12, 0),
];
/// Wie `BB_TIMER_HARDWARE_F405`, ohne die TIM8-Zeilen.
const BB_TIMER_HARDWARE_F411: &[(u8, u8, i8)] =
    &[(1, 0, 1), (1, 0, 2), (1, 4, 1), (1, 8, 1), (1, 12, 0)];

/// Taktgeber für einen Port. C: `bbFindPacerTimer`
/// (`src/platform/STM32/dshot_bitbang.c:373`): erster freier Eintrag von
/// `bbTimerHardware` in Tabellenreihenfolge. `only_tim` ist
/// `dev_useDshotBitbangedTimer` (1 = nur TIM1, 2 = nur TIM8), `earlier` die
/// schon vergebenen Taktgeber, `busy` die Ströme anderer Nutzer nach
/// `Stream::index`. C prüft dort zusätzlich die Timer-Besitzer; da Motoren im
/// Bitbang-Betrieb keinen Timer belegen, genügt hier `busy`.
fn pacer(
    family: Family,
    sysclk_hz: u32,
    only_tim: u8,
    earlier: &[Option<Pacer>],
    port: u8,
    busy: u16,
) -> Option<Pacer> {
    let candidates = match family {
        Family::F405 => BB_TIMER_HARDWARE_F405,
        Family::F411 => BB_TIMER_HARDWARE_F411,
    };
    for &(tim, channel, dmaopt) in candidates {
        if (only_tim == 1 && tim != 1) || (only_tim == 2 && tim != 8) {
            continue;
        }
        // Derselbe Timer und Kanal wie ein früherer Taktgeber: Konflikt.
        // C: Vergleich mit `bbPorts[index].timhw` in `bbFindPacerTimer`.
        if earlier
            .iter()
            .flatten()
            .any(|p| p.tim == tim && p.channel == channel / 4)
        {
            continue;
        }
        let Some(stream) = channel_stream(tim, channel, dmaopt) else {
            continue;
        };
        // C: `dmaGetOwner(dmaIdentifier)->owner == OWNER_FREE`
        if (busy >> stream.index()) & 1 == 1 {
            continue;
        }
        return Some(Pacer {
            port,
            tim,
            channel: channel / 4,
            clock_hz: timer_clock(family, sysclk_hz, tim),
            stream,
        });
    }
    None
}

/// Digitales Protokoll; `busy` sind belegte Ströme nach `Stream::index`.
/// `None`: analoges Protokoll, ein Pin ohne Timer, ein Motor ohne Strom, zwei
/// Motoren am selben Strom oder kein Taktgeber frei.
/// C: `dshotPwmDevInit` (`src/platform/common/stm32/dshot_dpwm.c:164`),
/// `dshotBitbangDevInit` (`src/platform/STM32/dshot_bitbang.c:854`),
/// `bbFindPacerTimer` und `isDshotBitbangActive`
/// (`src/platform/common/stm32/dshot_bitbang_shared.c:70`).
pub fn dshot(
    cfg: &Config,
    family: Family,
    sysclk_hz: u32,
    count: usize,
    busy: u16,
) -> Option<Setup> {
    let m = cfg.get::<MotorConfig>();
    let protocol = Protocol::from_config(m.dev_motorProtocol)?;
    let telemetry = m.dev_useDshotTelemetry != 0;
    let proshot = protocol == Protocol::Proshot1000;
    // C: `isDshotBitbangActive` auf F4: ON, oder AUTO mit Telemetrie ausser Proshot.
    let bitbang =
        m.dev_useDshotBitbang == 1 || (m.dev_useDshotBitbang == 2 && telemetry && !proshot);
    // C: `useBurstDshot` in `dshotPwmDevInit` wird nur bei DSHOT150/300/600 gesetzt,
    // ON oder AUTO ohne Telemetrie. Burst mit Telemetrie (ON) entfällt: der
    // Treiber kann beides nicht zugleich.
    let burst = !proshot && !telemetry && (m.dev_useBurstDshot == 1 || m.dev_useBurstDshot == 2);
    let mode = if bitbang {
        Mode::Port
    } else if burst {
        Mode::Burst
    } else {
        Mode::Channels
    };

    let lines = motor_lines(cfg, family, sysclk_hz, count)?;
    let count = count.min(MAX_MOTORS);

    match mode {
        Mode::Channels => {
            // Jeder Motor schreibt mit dem Strom seines Kanals; zwei Motoren am
            // selben Strom belegt C nicht zweimal (`dmaAllocate`).
            for i in 0..count {
                let stream = lines.get(i)?.as_ref()?.stream?;
                for j in 0..i {
                    let other = lines.get(j)?.as_ref()?.stream?;
                    if (stream.controller, stream.stream) == (other.controller, other.stream) {
                        return None;
                    }
                }
            }
        }
        Mode::Burst => {
            // Ein Strom je Timer schreibt alle vier CCRx. Zwei Motoren am selben
            // Timer dürfen den Strom teilen (C: Besitzer `OWNER_TIMUP` mit der
            // Timernummer), an verschiedenen Timern nicht.
            for i in 0..count {
                let line = lines.get(i)?.as_ref()?;
                let stream = line.update?;
                for j in 0..i {
                    let other = lines.get(j)?.as_ref()?;
                    let other_stream = other.update?;
                    if (stream.controller, stream.stream)
                        == (other_stream.controller, other_stream.stream)
                        && line.tim != other.tim
                    {
                        return None;
                    }
                }
            }
        }
        Mode::Port => {}
    }

    let mut pacers = [None; MAX_PORTS];
    if mode == Mode::Port {
        // Ports in der Reihenfolge, in der sie bei den Motoren vorkommen.
        // C: `bbFindMotorPort` und `bbAllocateMotorPort`
        // (`src/platform/STM32/dshot_bitbang.c:228`).
        let mut ports = [0u8; MAX_PORTS];
        let mut nports = 0usize;
        for i in 0..count {
            let port = lines.get(i)?.as_ref()?.pin.port;
            if !ports[..nports].contains(&port) {
                // C: `DSHOT_BITBANG_STATUS_TOO_MANY_PORTS`
                if nports >= MAX_PORTS {
                    return None;
                }
                ports[nports] = port;
                nports += 1;
            }
        }
        for k in 0..nports {
            let found = pacer(
                family,
                sysclk_hz,
                m.dev_useDshotBitbangedTimer,
                &pacers[..k],
                ports[k],
                busy,
            )?;
            if let Some(slot) = pacers.get_mut(k) {
                *slot = Some(found);
            }
        }
    }

    Some(Setup {
        lines,
        mode,
        protocol,
        bidirectional: telemetry,
        pacers,
    })
}
