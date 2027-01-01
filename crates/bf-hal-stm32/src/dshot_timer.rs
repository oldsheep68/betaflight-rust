// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/pwm_output_dshot.c und
// src/platform/common/stm32/pwm_output_dshot_shared.c
//! DShot und Proshot über Timer mit DMA: ein Strom je Motor (`Mode::Channels`) oder ein
//! Strom je Timer über das Burst-Register (`Mode::Burst`). Mit Telemetrie schaltet der
//! Kanal nach dem Paket auf Empfang, und `replies` liest die Antwort des Reglers aus.

use core::sync::atomic::{compiler_fence, Ordering};

use bf_drivers::dshot::{load_dma, load_dmar};
use bf_drivers::dshot_edges::{decode_edges, load_proshot, DSHOT_TELEMETRY_INVALID};

use crate::mmio::Mmio;
use crate::motor::{timer_base, Line, Mode, Protocol, Setup, Stream, MAX_MOTORS};
use crate::timer::{self, PullTo};

/// CCER der Timer, in `timer` nicht öffentlich
const CCER: u32 = 0x20;
/// Vergleichswert für ein 0-Bit. C: `MOTOR_BIT_0`
const BIT0: u32 = 7;
/// Vergleichswert für ein 1-Bit. C: `MOTOR_BIT_1`
const BIT1: u32 = 14;
/// Wörter je DShot-Paket. C: `DSHOT_DMA_BUFFER_SIZE`
const DSHOT_WORDS: u16 = 18;
/// Wörter je Proshot-Paket. C: `PROSHOT_DMA_BUFFER_SIZE`
const PROSHOT_WORDS: u16 = 6;
/// Werte, die der Empfangsstrom aufnimmt. C: `GCR_TELEMETRY_INPUT_LEN` (`MAX_GCR_EDGES`)
const INPUT_LEN: u32 = 22;
/// So viele Flanken müssen mindestens da sein, damit dekodiert wird. C: `MIN_GCR_EDGES`
const MIN_EDGES: u32 = 7;
/// SxCR ohne EN, Kanal und TCIE: Richtung zur Peripherie, MINC, je ein Wort, Vorrang hoch
const STREAM_CR: u32 = 1 << 6 | 1 << 10 | 2 << 11 | 2 << 13 | 2 << 16;
/// SxCR: Interrupt bei Übertragungsende. C: `DMA_IT_TC`
const TCIE: u32 = 1 << 4;
/// SxFCR: FIFO an, Schwelle ein Viertel (Kanäle). C: `DMA_FIFOMode_Enable` mit
/// `DMA_FIFOThreshold_1QuarterFull` auf dem Resetwert von SxFCR
const FIFO_CHANNEL: u32 = 0x24;
/// SxFCR: FIFO an, Schwelle voll (Burst). C: `DMA_FIFOThreshold_Full`
const FIFO_BURST: u32 = 0x27;
/// Resetwert von SxFCR, den `DMA_DeInit` schreibt
const FIFO_RESET: u32 = 0x21;
/// DCR für den Burst: CCR1 als Basis, vier Übertragungen.
/// C: `TIM_DMAConfig(TIM_DMABase_CCR1, TIM_DMABurstLength_4Transfers)`
const BURST_DCR: u32 = 0x030D;
/// DIER: DMA-Anforderung des Überlaufereignisses. C: `TIM_DMA_Update`
const UDE: u32 = 1 << 8;
/// Fester Anteil der Totzeit nach dem Umschalten auf Empfang. C: `DSHOT_TELEMETRY_DEADTIME_US`
const DEADTIME_US: i32 = 35;

/// Puffer je Motor, beim Burst je Timer. C: `dshotDmaBuffer` und `dshotBurstDmaBuffer`
pub struct Buffers(pub [[u32; 72]; MAX_MOTORS]);

impl Default for Buffers {
    fn default() -> Self {
        Self([[0; 72]; MAX_MOTORS])
    }
}

/// Ein eingerichteter Motor. C: `motorDmaOutput_t`
#[derive(Clone, Copy)]
struct Motor {
    line: Line,
    /// Strom des Motors, beim Burst der gemeinsame Strom des Timers. C: `dmaRef`
    stream: Stream,
    /// Index des Timers in `DshotTimer::timers`
    timer: usize,
    /// Bit in DIER für den Kanal, 0 beim Burst. C: `timerDmaSource`
    source: u32,
    /// Zeile in `Buffers`
    row: usize,
}

/// Ein Timer mit Motoren. C: `motorDmaTimer_t`
#[derive(Clone, Copy)]
struct TimerState {
    tim: u8,
    /// Strom des Überlaufereignisses, nur beim Burst. C: `dmaBurstRef`
    stream: Option<Stream>,
    /// Angesammelte DMA-Anforderungen der Kanäle. C: `timerDmaSources`
    sources: u32,
    /// NDTR des Burst-Stroms. C: `dmaBurstLength`
    burst_len: u16,
}

/// DShot über Timer und DMA. C: `dmaMotors` mit `dmaMotorTimers`
pub struct DshotTimer<M: Mmio> {
    mmio: M,
    setup: Setup,
    buffers: &'static mut Buffers,
    motors: [Option<Motor>; MAX_MOTORS],
    timers: [Option<TimerState>; MAX_MOTORS],
    timer_count: usize,
    /// Eingerichtete Ströme als Bitmaske über `Stream::index`
    streams: u16,
    /// Totzeit nach dem Umschalten auf Empfang in µs. C: `dshotTelemetryDeadtimeUs`
    deadtime_us: i32,
    /// Zeitpunkt des ersten Umschaltens auf Empfang, 0 wenn keins läuft. C: `inputStampUs`
    input_stamp_us: u32,
    /// Kanal ist Eingang. C: `isInput`
    is_input: [bool; MAX_MOTORS],
}

/// Strom anhalten und auf die Resetwerte stellen.
/// C: `xDMA_Cmd(DISABLE)` und `xDMA_DeInit` (`DMA_DeInit`)
fn deinit_stream(m: &impl Mmio, stream: Stream) {
    let cr = stream.registers();
    m.modify(cr, 1, 0);
    m.write(cr, 0);
    m.write(cr + 4, 0);
    m.write(cr + 8, 0);
    m.write(cr + 12, 0);
    m.write(cr + 16, 0);
    m.write(cr + 20, FIFO_RESET);
    timer::clear_flags(m, stream);
}

/// Strom mit den DShot-Werten einrichten, ohne zu starten; TCIE ist danach an.
/// C: `xDMA_Init` (`DMA_Init`) und `xDMA_ITConfig(DMA_IT_TC, ENABLE)`
fn init_stream(m: &impl Mmio, stream: Stream, fifo: u32, ndtr: u16, par: u32, mar: u32) {
    let cr = stream.registers();
    m.write(cr, STREAM_CR | u32::from(stream.channel & 7) << 25);
    m.write(cr + 20, fifo);
    m.write(cr + 4, u32::from(ndtr));
    m.write(cr + 8, par);
    m.write(cr + 12, mar);
    m.modify(cr, 0, TCIE);
}

/// Kanal freigeben. C: `TIM_CCxCmd` beziehungsweise `TIM_CCxNCmd` mit Enable
fn ccer_enable(m: &impl Mmio, line: &Line) {
    let bit = (if line.complementary { 4u32 } else { 1 }) << (4 * u32::from(line.channel & 3));
    m.modify(timer_base(line.tim) + CCER, bit, bit);
}

impl<M: Mmio> DshotTimer<M> {
    /// Richtet alles ein, sendet nichts. `None`: falsche Betriebsart, Strom fehlt oder hält nicht an.
    ///
    /// C: `pwmDshotMotorHardwareConfig` für alle Motoren
    pub fn new(mmio: M, setup: &Setup, buffers: &'static mut Buffers) -> Option<Self> {
        if setup.mode == Mode::Port || (setup.mode == Mode::Burst && setup.bidirectional) {
            return None;
        }
        let burst = setup.mode == Mode::Burst;
        let protocol = setup.protocol;
        let counter_hz = protocol.counter_hz();
        let words = if protocol == Protocol::Proshot1000 {
            PROSHOT_WORDS
        } else {
            DSHOT_WORDS
        };
        let mut d = Self {
            mmio,
            setup: *setup,
            buffers,
            motors: [None; MAX_MOTORS],
            timers: [None; MAX_MOTORS],
            timer_count: 0,
            streams: 0,
            deadtime_us: DEADTIME_US + (1_000_000 * 16 * 20 / counter_hz) as i32,
            input_stamp_us: 0,
            is_input: [false; MAX_MOTORS],
        };
        for (i, line) in setup.lines.iter().enumerate() {
            let Some(line) = line else { continue };
            let stream = if burst { line.update } else { line.stream };
            let stream = stream?;
            // Timer in Reihenfolge des ersten Auftretens. C: `getTimerIndex`
            let mut t = 0;
            while t < d.timer_count && d.timers[t].map(|x| x.tim) != Some(line.tim) {
                t += 1;
            }
            if t == d.timer_count {
                let slot = d.timers.get_mut(t)?;
                *slot = Some(TimerState {
                    tim: line.tim,
                    stream: burst.then_some(stream),
                    sources: 0,
                    burst_len: words * 4,
                });
                d.timer_count += 1;
            }
            // C: `configureTimer = (timerIndex == dmaMotorTimerCount-1)`
            let configure_timer = t == d.timer_count - 1;
            // Pin an den Timer legen; der Widerstand folgt der Inversion ohne Telemetrie.
            // C: `IOConfigGPIOAF` mit `pupMode`
            let pull = if line.inverted {
                PullTo::Low
            } else {
                PullTo::High
            };
            timer::pin_to_timer(&d.mmio, line, true, pull);
            if configure_timer {
                timer::enable_clock(&d.mmio, line.tim);
                let base = timer_base(line.tim);
                // C: `TIM_Cmd(timer, DISABLE)` vor `TIM_TimeBaseInit`
                d.mmio.modify(base + timer::CR1, timer::CEN, 0);
                let psc = (libm::rintf(line.clock_hz as f32 / counter_hz as f32 + 0.01) as i32 - 1)
                    as u16;
                timer::time_base(&d.mmio, line.tim, psc, (protocol.period() - 1) as u16);
            }
            let first = d.streams >> stream.index() & 1 == 0;
            if first {
                if !timer::stop(&d.mmio, stream) {
                    return None;
                }
                timer::enable_dma_clock(&d.mmio, stream);
                d.streams |= 1 << stream.index();
            }
            let row = if burst { t } else { i };
            let source = if burst {
                0
            } else {
                timer::dma_source(line.channel)
            };
            d.motors[i] = Some(Motor {
                line: *line,
                stream,
                timer: t,
                source,
                row,
            });
            // Strom einrichten und Kanal als Ausgang. C: `xDMA_DeInit` und
            // `pwmDshotSetDirectionOutput`; beim Burst teilen sich die Motoren
            // des Timers den Strom, deshalb nur einmal je Strom.
            if first {
                deinit_stream(&d.mmio, stream);
                timer::output_channel(&d.mmio, line, setup.bidirectional, 0);
                init_stream(
                    &d.mmio,
                    stream,
                    if burst { FIFO_BURST } else { FIFO_CHANNEL },
                    if burst { words } else { 0 },
                    if burst {
                        timer_base(line.tim) + timer::DMAR
                    } else {
                        timer::ccr(line.tim, line.channel)
                    },
                    d.mar(row),
                );
            } else {
                timer::output_channel(&d.mmio, line, setup.bidirectional, 0);
            }
            let base = timer_base(line.tim);
            // C: `TIM_Cmd(timer, ENABLE)` und `TIM_CCxCmd` beziehungsweise `TIM_CCxNCmd`
            d.mmio.modify(base + timer::CR1, 0, timer::CEN);
            ccer_enable(&d.mmio, line);
            if configure_timer {
                // C: `TIM_ARRPreloadConfig(ENABLE)`, `TIM_CtrlPWMOutputs(ENABLE)`, `TIM_Cmd(ENABLE)`
                d.mmio.modify(base + timer::CR1, 0, timer::ARPE);
                timer::enable_outputs(&d.mmio, line.tim);
                d.mmio.modify(base + timer::CR1, 0, timer::CEN);
            }
            if setup.bidirectional {
                // Hohe Leitung beim Start vermeiden. C: `*timerChCCR(timerHardware) = 0xffff`
                d.mmio.write(timer::ccr(line.tim, line.channel), 0xFFFF);
            }
        }
        Some(d)
    }

    /// Ein Paket je Motor. `false`: Die Antwort läuft noch, es wurde nichts geändert (F-120).
    ///
    /// C: `pwmWriteDshotInt` und `pwmCompleteDshotMotorUpdate`
    pub fn write(&mut self, packets: &[u16; MAX_MOTORS], now_us: u32) -> bool {
        // C-FIX(F-120): nicht in den laufenden Empfang schreiben
        if self.waiting(now_us) {
            return false;
        }
        let burst = self.setup.mode == Mode::Burst;
        let proshot = self.setup.protocol == Protocol::Proshot1000;
        let words = self.words();
        let reload = self.setup.protocol.period() - 1;
        // Puffer füllen. C: `loadDmaBuffer` in `pwmWriteDshotInt`
        for (i, motor) in self.motors.iter().enumerate() {
            let Some(motor) = motor else { continue };
            let packet = packets[i];
            let row = &mut self.buffers.0[motor.row];
            if proshot {
                if burst {
                    load_proshot(packet, 4, usize::from(motor.line.channel), row);
                } else {
                    load_proshot(packet, 1, 0, row);
                }
            } else if burst {
                load_dmar(packet, usize::from(motor.line.channel), BIT0, BIT1, row);
            } else if let Some(out) = first_words(row) {
                load_dma(packet, BIT0, BIT1, out);
            }
        }
        // Vor dem Start der Ströme die Puffer für den DMA sichtbar machen
        compiler_fence(Ordering::SeqCst);
        if burst {
            // C: Burst-Zweig von `pwmCompleteDshotMotorUpdate`
            for t in self.timers[..self.timer_count].iter().flatten() {
                let Some(stream) = t.stream else { continue };
                let base = timer_base(t.tim);
                self.mmio
                    .write(stream.registers() + 4, u32::from(t.burst_len));
                self.mmio.modify(stream.registers(), 0, 1);
                self.mmio.write(base + timer::DCR, BURST_DCR);
                self.mmio.modify(base + timer::DIER, 0, UDE);
            }
        } else {
            // Ströme starten und Anforderungen sammeln. C: `xDMA_SetCurrDataCounter`,
            // `xDMA_Cmd(ENABLE)` und `timerDmaSources |= timerDmaSource`
            for motor in self.motors.iter().flatten() {
                self.mmio
                    .write(motor.stream.registers() + 4, u32::from(words));
                self.mmio.modify(motor.stream.registers(), 0, 1);
                if let Some(Some(t)) = self.timers.get_mut(motor.timer) {
                    t.sources |= motor.source;
                }
            }
            // Je Timer ARR, Zähler auf 0 und alle Anforderungen in einem Zugriff,
            // damit alle Motoren gleichzeitig senden. C: `pwmCompleteDshotMotorUpdate`
            for t in self.timers[..self.timer_count].iter_mut().flatten() {
                let base = timer_base(t.tim);
                self.mmio.modify(base + timer::CR1, timer::ARPE, 0);
                self.mmio.write(base + timer::ARR, reload);
                self.mmio.modify(base + timer::CR1, 0, timer::ARPE);
                self.mmio.write(base + timer::CNT, 0);
                self.mmio.modify(base + timer::DIER, 0, t.sources);
                t.sources = 0;
            }
        }
        true
    }

    /// Strom fertig. C: `motor_DMA_IRQHandler`
    pub fn on_interrupt(&mut self, stream: Stream, now_us: u32) {
        // Nur der Fertig-Merker interessiert. C: `DMA_GET_FLAG_STATUS(descriptor, DMA_IT_TCIF)`
        if self.mmio.read(stream.status()) & (timer::DONE << stream.shift()) == 0 {
            return;
        }
        let burst = self.setup.mode == Mode::Burst;
        // Zugehörigen Timer und Motor finden
        let (tim, request, motor) = if burst {
            let found = self.timers[..self.timer_count]
                .iter()
                .find_map(|t| match t {
                    Some(t) if t.stream == Some(stream) => Some(t.tim),
                    _ => None,
                });
            let Some(tim) = found else { return };
            (tim, UDE, None)
        } else {
            let found = self.motors.iter().enumerate().find_map(|(i, m)| match m {
                Some(m) if m.stream == stream => Some((i, *m)),
                _ => None,
            });
            let Some((i, m)) = found else { return };
            (m.line.tim, m.source, Some((i, m)))
        };
        // Strom und Anforderung aus. C: `xDMA_Cmd(DISABLE)` und `TIM_DMACmd(DISABLE)`
        self.mmio.modify(stream.registers(), 1, 0);
        self.mmio.modify(timer_base(tim) + timer::DIER, request, 0);
        // Warten, bis der Strom steht. C: `while (stream->CR & DMA_SxCR_EN)`
        timer::stop(&self.mmio, stream);
        // Alle Merker löschen. C: `DMA_CLEAR_FLAG`
        timer::clear_flags(&self.mmio, stream);
        // Mit Telemetrie auf Empfang schalten. C: `pwmDshotSetDirectionInput`
        if self.setup.bidirectional && !burst {
            let Some((i, motor)) = motor else { return };
            let cr = stream.registers();
            let base = timer_base(motor.line.tim);
            // Ausgang und Eingang teilen Kanal, Adressen und Breiten; nur Richtung
            // und TCIE wechseln. C: `CLEAR_BIT(CR, DMA_SxCR_DIR | DMA_SxCR_TCIE)`
            self.mmio.modify(cr, 0xC0 | TCIE, 0);
            self.is_input[i] = true;
            if self.input_stamp_us == 0 {
                self.input_stamp_us = now_us;
            }
            self.mmio.modify(base + timer::CR1, 0, timer::ARPE);
            self.mmio.write(base + timer::ARR, u32::MAX);
            timer::input_channel(&self.mmio, &motor.line);
            self.mmio.write(cr + 4, INPUT_LEN);
            self.mmio.modify(cr, 0, 1);
            self.mmio.modify(base + timer::DIER, 0, motor.source);
        }
    }

    /// Antworten seit dem letzten Paket, danach sind die Kanäle wieder Ausgänge.
    /// `None`: keine Antwort des Motors, 0xFFFF: ungültig.
    /// `false`: Die Antwort läuft noch, `out` und Register unverändert.
    ///
    /// C: `pwmTelemetryDecode`
    pub fn replies(&mut self, now_us: u32, out: &mut [Option<u32>; MAX_MOTORS]) -> bool {
        if !self.setup.bidirectional {
            out.fill(None);
            return true;
        }
        // C-FIX(F-120): solange die Antwort läuft, nichts ändern
        if self.waiting(now_us) {
            return false;
        }
        compiler_fence(Ordering::SeqCst);
        for (i, slot) in out.iter_mut().enumerate() {
            let motor = self.motors.get(i).copied().flatten();
            let Some(motor) = motor else {
                *slot = None;
                continue;
            };
            let mut answer = None;
            if self.is_input[i] {
                let ndtr = self.mmio.read(motor.stream.registers() + 4);
                // Flanken seit dem Umschalten. C: `GCR_TELEMETRY_INPUT_LEN - xDMA_GetCurrDataCounter`
                let edges = INPUT_LEN.wrapping_sub(ndtr);
                // Anforderung aus. C: `TIM_DMACmd(..., DISABLE)`
                self.mmio
                    .modify(timer_base(motor.line.tim) + timer::DIER, motor.source, 0);
                if edges > MIN_EDGES {
                    let row = &self.buffers.0[motor.row];
                    answer = Some(match row.get(..edges as usize) {
                        Some(slice) => decode_edges(slice),
                        // NDTR über INPUT_LEN: C läse ausserhalb, hier ungültig
                        None => DSHOT_TELEMETRY_INVALID,
                    });
                }
            }
            *slot = answer;
            // Zurück auf Ausgabe, für jeden Motor. C: `pwmDshotSetDirectionOutput`
            self.set_direction_output(i);
        }
        self.input_stamp_us = 0;
        // Kanäle freigeben. C: `dshotEnableChannels`
        for motor in self.motors.iter().flatten() {
            ccer_enable(&self.mmio, &motor.line);
        }
        true
    }

    /// Kanal zurück auf Ausgabe schalten. C: `pwmDshotSetDirectionOutput`
    fn set_direction_output(&mut self, i: usize) {
        let Some(motor) = self.motors.get(i).copied().flatten() else {
            return;
        };
        let burst = self.setup.mode == Mode::Burst;
        deinit_stream(&self.mmio, motor.stream);
        self.is_input[i] = false;
        // Preload aus, Kanal als Ausgang, Preload an. C: `timerOCPreloadConfig` und `timerOCInit`
        timer::output_channel(&self.mmio, &motor.line, self.setup.bidirectional, 0);
        init_stream(
            &self.mmio,
            motor.stream,
            if burst { FIFO_BURST } else { FIFO_CHANNEL },
            if burst { self.words() } else { 0 },
            if burst {
                timer_base(motor.line.tim) + timer::DMAR
            } else {
                timer::ccr(motor.line.tim, motor.line.channel)
            },
            self.mar(motor.row),
        );
    }

    /// Totzeit nach dem Umschalten auf Empfang. C: Vergleich in `pwmTelemetryDecode`;
    /// C-FIX(F-120): Auch `write` wartet, statt in den laufenden Empfang zu schreiben.
    /// Ohne Umschalten (Stempel 0) läuft kein Empfang.
    fn waiting(&self, now_us: u32) -> bool {
        if self.input_stamp_us == 0 {
            return false;
        }
        let since = now_us.wrapping_sub(self.input_stamp_us) as i32;
        since >= 0 && since < self.deadtime_us
    }

    /// Wörter je Paket. C: Rückgabe von `loadDmaBuffer`
    fn words(&self) -> u16 {
        if self.setup.protocol == Protocol::Proshot1000 {
            PROSHOT_WORDS
        } else {
            DSHOT_WORDS
        }
    }

    /// Untere Hälfte der Pufferadresse für M0AR
    fn mar(&self, row: usize) -> u32 {
        match self.buffers.0.get(row) {
            Some(r) => core::ptr::from_ref(r).addr() as u32,
            None => 0,
        }
    }
}

/// Die ersten 18 Wörter einer Zeile als Array für `load_dma`; 18 passt in 72.
fn first_words(row: &mut [u32; 72]) -> Option<&mut [u32; 18]> {
    row.get_mut(..DSHOT_WORDS as usize)?.try_into().ok()
}
