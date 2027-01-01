// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/dshot_bitbang.c und
// src/platform/STM32/dshot_bitbang_stdperiph.c
//! DShot über GPIO-Ports (Bitbang): Ein DMA-Strom je Port schreibt die Pegel
//! aller Motoren des Ports nach BSRR, getaktet von TIM1 oder TIM8. Mit
//! Telemetrie tastet derselbe Strom nach dem Paket den Port ab. Fehler am
//! Strom (TEIF) und hängende Rahmen führen beim nächsten `write` zum Neuladen.

use core::sync::atomic::{compiler_fence, Ordering};

use crate::mmio::Mmio;
use crate::motor::{timer_base, Mode, Pacer, Protocol, Setup, Stream, MAX_MOTORS, MAX_PORTS};
use crate::timer::{self, PullTo};

/// CCMR1 der Timer, in `timer` nicht öffentlich
const CCMR1: u32 = 0x18;
/// CCER der Timer, in `timer` nicht öffentlich
const CCER: u32 = 0x20;
/// GPIO MODER
const MODER: u32 = 0x00;
/// GPIO IDR, Quelle des Empfangsstroms
const IDR: u32 = 0x10;
/// GPIO BSRR, Ziel des Ausgabestroms
const BSRR: u32 = 0x18;

/// Wörter je Ausgabepaket: 16 Bits zu 3 Zuständen plus 3 Haltezustände.
/// C: `MOTOR_DSHOT_BUF_LENGTH`
const OUTPUT_WORDS: u16 = 51;
/// Abtastwerte je Empfang. C: `DSHOT_BB_PORT_IP_BUF_LENGTH`
const INPUT_WORDS: u16 = 140;
/// Bits je Paket. C: `MOTOR_DSHOT_FRAME_BITS`
const FRAME_BITS: usize = 16;
/// Zustände je Bit. C: `MOTOR_DSHOT_STATE_PER_SYMBOL`
const STATES: usize = 3;
/// SxCR Ausgabe ohne EN und Kanal: Richtung zur Peripherie, MINC, je ein Wort,
/// Vorrang hoch, TCIE. C: `bbDMAPreconfigure` mit `outputDmaInit`
const OUT_CR: u32 = 1 << 6 | 1 << 10 | 2 << 11 | 2 << 13 | 2 << 16 | 1 << 4;
/// SxCR Empfang ohne EN und Kanal: Richtung zum Speicher, MINC, halbwortweise
/// an der Peripherie, Vorrang sehr hoch, TCIE. C: `bbDMAPreconfigure` mit `inputDmaInit`
const IN_CR: u32 = 1 << 10 | 1 << 11 | 2 << 13 | 3 << 16 | 1 << 4;
/// SxFCR: FIFO an, Schwelle ein Viertel. C: `DMA_FIFOMode_Enable` mit
/// `DMA_FIFOThreshold_1QuarterFull` auf dem Resetwert von SxFCR
const FIFO: u32 = 0x24;
/// Merker TEIF ab `Stream::shift`
const TEIF: u32 = 1 << 3;
/// Merker, die den Interrupt auslösen. C: `bbDMAEventPending` (TCIF | TEIF)
const EVENTS: u32 = timer::DONE | TEIF;

/// Richtung des Ports. C: `DSHOT_BITBANG_DIRECTION_OUTPUT` und `DSHOT_BITBANG_DIRECTION_INPUT`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Output,
    Input,
}

/// Ein GPIO-Port mit seinen Motoren. C: `bbPort_t`
#[derive(Clone, Copy)]
struct Port {
    /// Taktgeber des Ports. C: `timhw` mit `dmaResource`
    pacer: Pacer,
    /// Zeile in `Buffers`. C: Index in `bbPorts`
    row: usize,
    /// Basisadresse des GPIO-Ports. C: `gpio`
    gpio: u32,
    /// MODER-Maske der Motorpins. C: `gpioModeMask`
    mode_mask: u32,
    /// MODER-Wert für Ausgabe. C: `gpioModeOutput`
    mode_output: u32,
    /// Ruhepegel als ganzes BSRR-Wort. C: `gpioIdleBSRR`, hier volle 32 Bit (`C-FIX(F-121)`)
    idle_bsrr: u32,
    /// ARR für die Ausgabe. C: `outputARR`
    output_arr: u16,
    /// ARR für den Empfang. C: `inputARR`
    input_arr: u16,
    /// Richtung. C: `direction`
    direction: Direction,
    /// Ein Ausgaberahmen läuft, seine Fertigmeldung steht noch aus. C: `outputPending`
    output_pending: bool,
    /// Der Empfang läuft noch. C: `telemetryPending`
    telemetry_pending: bool,
    /// Der Empfang wurde nach der Wartezeit abgebrochen. C: `telemetryAborted`
    telemetry_aborted: bool,
    /// Der Strom muss vor dem nächsten Paket neu geladen werden. C: `reinitRequired`
    reinit_required: bool,
    /// Der Fehler dieses Ports ist schon gezählt. C: `failureCounted`
    failure_counted: bool,
}

/// Ein Motor an einem Port. C: `bbMotor_t` ohne die Befehlsverwaltung
#[derive(Clone, Copy)]
struct Motor {
    /// Pin-Nummer im Port. C: `pinIndex`
    pin: u8,
    /// Zeile des Ports in `ports`
    row: usize,
}

/// Puffer für Ausgabe und Empfang je Port. C: `bbOutputBuffer` und `bbInputBuffer`
pub struct Buffers {
    /// Ausgabe: 51 Wörter je Port. C: `bbOutputBuffer`
    pub output: [[u32; OUTPUT_WORDS as usize]; MAX_PORTS],
    /// Empfang: 140 Halbwörter je Port. C: `bbInputBuffer`
    pub input: [[u16; INPUT_WORDS as usize]; MAX_PORTS],
}

impl Default for Buffers {
    /// Alles 0, von Hand (Arrays über 32 Elemente haben kein `Default`).
    fn default() -> Self {
        Self {
            output: [[0; OUTPUT_WORDS as usize]; MAX_PORTS],
            input: [[0; INPUT_WORDS as usize]; MAX_PORTS],
        }
    }
}

/// DShot über GPIO-Ports. C: `bbPorts` mit `bbPacers` und `bbMotors`
pub struct DshotPort<M: Mmio> {
    mmio: M,
    buffers: &'static mut Buffers,
    ports: [Option<Port>; MAX_PORTS],
    port_count: usize,
    motors: [Option<Motor>; MAX_MOTORS],
    /// Der Regler antwortet auf derselben Leitung. C: `useDshotTelemetry`
    bidirectional: bool,
    /// Wartezeit für den Empfang in µs. C: `bbTelemetryTimeoutUs`
    telemetry_timeout_us: u32,
    /// Zeit, nach der ein gesendetes Paket als hängend gilt. C: `bbOutputTimeoutUs`
    output_timeout_us: u32,
    /// Zeitpunkt des letzten Sendens. C: `lastSendUs`
    last_send_us: u32,
    /// Zahl der gescheiterten Pakete. C: `debug[2]` in `bbCheckLastFrame`
    failures: u32,
    /// Taktgeber mit ihren gesammelten DMA-Anforderungen. C: `bbPacers`
    pacers: [(u8, u32); MAX_PORTS],
    pacer_count: usize,
}

/// Erste Adresse des GPIO-Ports. C: `GPIOA_BASE + (port << 10)`
fn gpio_base(port: u8) -> u32 {
    0x4002_0000 + u32::from(port) * 0x400
}

/// Stromregister laden in der Reihenfolge von `bbLoadDMARegs`: CR, FCR, NDTR, PAR, M0AR.
/// `control` ist SxCR ohne EN und ohne Kanal; der Kanal folgt aus `stream`.
/// C: `bbLoadDMARegs` beziehungsweise `xDMA_Init` in `bbDMAPreconfigure`
fn load_stream(
    m: &impl Mmio,
    stream: Stream,
    control: u32,
    count: u16,
    peripheral: u32,
    memory: u32,
) {
    let cr = stream.registers();
    m.write(cr, control | u32::from(stream.channel & 7) << 25);
    m.write(cr + 20, FIFO);
    m.write(cr + 4, u32::from(count));
    m.write(cr + 8, peripheral);
    m.write(cr + 12, memory);
}

/// Kanal des Taktgebers: PWM-Modus 1, Polarität low, Vergleichswert 10, Ruhepegel an,
/// kein Preload, kein `enable_outputs`, Zähler läuft danach.
/// C: `bbTimerChannelInit` mit `timerOCInit`; `timer::output_channel` schaltet den
/// Preload an, deshalb steht hier eine eigene Funktion.
fn pacer_channel(m: &impl Mmio, tim: u8, channel: u8) {
    let base = timer_base(tim);
    let ch = u32::from(channel & 3);
    let shift = 4 * ch;
    let half = 8 * (ch % 2);
    let ccmr = base + CCMR1 + 4 * (ch / 2);
    // Timer anhalten. C: `TIM_Cmd(DISABLE)`
    m.modify(base + timer::CR1, timer::CEN, 0);
    // Kanal sperren. C: `TIMx->CCER &= ~CCxE` in `TIM_OCxInit`
    m.modify(base + CCER, 1 << shift, 0);
    // Ruhepegel an, Gegenausgang aus (nur TIM1 und TIM8). C: `TIM_OCIdleState_Set`
    if tim == 1 || tim == 8 {
        let ois = 1 << (8 + 2 * ch);
        let oisn = if ch < 3 { 1 << (9 + 2 * ch) } else { 0 };
        m.modify(base + timer::CR2, ois | oisn, ois);
    }
    // PWM-Modus 1; das Preload-Bit bleibt unangetastet. C: `TIM_OCxInit`
    m.modify(ccmr, 0x73 << half, 0x60 << half);
    // Vergleichswert 10. C: `TIM_Pulse = 10`
    m.write(timer::ccr(tim, channel), 10);
    // Ausgang an, Polarität low, Gegenausgang aus. C: CCER am Ende von `TIM_OCxInit`
    m.modify(base + CCER, 0xF << shift, 0x3 << shift);
    // Timer weiterlaufen lassen. C: `TIM_Cmd(ENABLE)`
    m.modify(base + timer::CR1, 0, timer::CEN);
}

impl<M: Mmio> DshotPort<M> {
    /// Pins als Ausgang auf low, sofort nach dem Start; der Widerstand folgt `line.inverted`.
    /// C: `dshotBitbangDevInit`, `C-FIX(F-119)`
    pub fn hold_low(mmio: &M, setup: &Setup) {
        for line in setup.lines.iter().flatten() {
            let pull = if line.inverted {
                PullTo::Low
            } else {
                PullTo::High
            };
            timer::pin_to_output(mmio, line.pin, false, pull);
        }
    }

    /// Ports, Timer und Ströme einrichten, nichts senden.
    /// `None`: falsche Betriebsart, Proshot, Port ohne Taktgeber, Strom hält nicht an.
    /// C: `bbPostInit` mit `bbMotorConfig`
    pub fn new(mmio: M, setup: &Setup, buffers: &'static mut Buffers) -> Option<Self> {
        if setup.mode != Mode::Port || setup.protocol == Protocol::Proshot1000 {
            return None;
        }
        let bidirectional = setup.bidirectional;
        // C: `getDshotBaseFrequency` und `bbTimebaseSetup`; die Raten sind nie 0
        let output_freq = setup.protocol.bit_rate() * 3;
        let input_freq = setup.protocol.bit_rate() * 3 * 5 * 2 * 3 / 24;
        let telemetry_timeout_us = (u32::from(INPUT_WORDS) * 1_000_000 / input_freq) * 5 / 4;
        let output_timeout_us = u32::from(OUTPUT_WORDS) * 1_000_000 / output_freq * 2;

        let mut ports: [Option<Port>; MAX_PORTS] = [None; MAX_PORTS];
        let mut motors: [Option<Motor>; MAX_MOTORS] = [None; MAX_MOTORS];
        let mut port_count = 0usize;
        for (i, line) in setup.lines.iter().enumerate() {
            let Some(line) = line else { continue };
            // Zeile des Ports finden oder neu anlegen.
            // C: `bbFindMotorPort` und `bbAllocateMotorPort`
            let mut row = None;
            for (r, p) in ports.iter().take(port_count).enumerate() {
                if matches!(p, Some(p) if p.pacer.port == line.pin.port) {
                    row = Some(r);
                    break;
                }
            }
            let row = match row {
                Some(r) => r,
                None => {
                    if port_count >= MAX_PORTS {
                        return None;
                    }
                    // Port ohne Taktgeber bleibt unbenutzbar. C: `DSHOT_BITBANG_STATUS_NO_PACER`
                    let pacer = setup
                        .pacers
                        .iter()
                        .flatten()
                        .find(|p| p.port == line.pin.port)?;
                    let slot = ports.get_mut(port_count)?;
                    *slot = Some(Port {
                        pacer: *pacer,
                        row: port_count,
                        gpio: gpio_base(line.pin.port),
                        mode_mask: 0,
                        mode_output: 0,
                        idle_bsrr: 0,
                        output_arr: 0,
                        input_arr: 0,
                        direction: Direction::Output,
                        output_pending: false,
                        telemetry_pending: false,
                        telemetry_aborted: false,
                        reinit_required: false,
                        failure_counted: false,
                    });
                    port_count += 1;
                    port_count - 1
                }
            };
            let pin = line.pin.num & 15;
            if let Some(slot) = motors.get_mut(i) {
                *slot = Some(Motor { pin, row });
            }
            if let Some(Some(p)) = ports.get_mut(row) {
                p.mode_mask |= 3 << (2 * pin);
                p.mode_output |= 1 << (2 * pin);
                // Ruhepegel: mit Telemetrie high, sonst low. C: `bbGpioSetup`
                p.idle_bsrr |= if bidirectional {
                    1 << pin
                } else {
                    1 << (pin + 16)
                };
            }
        }

        // Timer, Ströme und Zeitbasen je Port. C: `bbMotorConfig` für einen neuen Port
        for row in 0..port_count {
            let Some(p) = ports.get(row).copied().flatten() else {
                continue;
            };
            let pacer = p.pacer;
            // C: `bbTimebaseSetup`: PSC 0, ARR aus Takt und Rate
            let output_arr = (pacer.clock_hz / output_freq).wrapping_sub(1) as u16;
            let input_arr = (pacer.clock_hz / input_freq).wrapping_sub(1) as u16;
            if let Some(Some(p)) = ports.get_mut(row) {
                p.output_arr = output_arr;
                p.input_arr = input_arr;
            }
            timer::enable_clock(&mmio, pacer.tim);
            // C: `bbTIM_TimeBaseInit` mit PSC 0 und ARPE
            timer::time_base(&mmio, pacer.tim, 0, output_arr);
            mmio.modify(timer_base(pacer.tim) + timer::CR1, 0, timer::ARPE);
            pacer_channel(&mmio, pacer.tim, pacer.channel);
            timer::enable_dma_clock(&mmio, pacer.stream);
            // C: `bbDMAPreconfigure` für Ausgabe und Empfang (mit Register-Cache)
            let out_mar = match buffers.output.get(p.row) {
                Some(r) => core::ptr::from_ref(r).addr() as u32,
                None => 0,
            };
            let in_mar = match buffers.input.get(p.row) {
                Some(r) => core::ptr::from_ref(r).addr() as u32,
                None => 0,
            };
            load_stream(
                &mmio,
                pacer.stream,
                OUT_CR,
                OUTPUT_WORDS,
                p.gpio + BSRR,
                out_mar,
            );
            load_stream(
                &mmio,
                pacer.stream,
                IN_CR,
                INPUT_WORDS,
                p.gpio + IDR,
                in_mar,
            );
        }

        // Ausgabepuffer einmal vorbereiten. C: `bbOutputDataInit` je Motor
        for motor in motors.iter().flatten() {
            let Some(p) = ports.get(motor.row).copied().flatten() else {
                continue;
            };
            // Umkehrung nur nach `bidirectional`. C: `DSHOT_BITBANG_INVERTED` bei Telemetrie
            let (set_mask, reset_mask) = if bidirectional {
                (1u32 << (motor.pin + 16), 1u32 << motor.pin)
            } else {
                (1u32 << motor.pin, 1u32 << (motor.pin + 16))
            };
            if let Some(row) = buffers.output.get_mut(p.row) {
                for symbol in 0..FRAME_BITS {
                    let base = symbol * STATES;
                    if let Some(w) = row.get_mut(base) {
                        *w |= set_mask;
                    }
                    if let Some(w) = row.get_mut(base + 1) {
                        *w = 0;
                    }
                    if let Some(w) = row.get_mut(base + 2) {
                        *w |= reset_mask;
                    }
                }
                // Ein Haltebit, das den Ruhepegel hält, damit der Regler das
                // letzte Bit abtasten kann. C: `hold_bit_index` in `bbOutputDataInit`
                let hold = FRAME_BITS * STATES;
                if let Some(w) = row.get_mut(hold) {
                    *w |= reset_mask;
                }
                if let Some(w) = row.get_mut(hold + 1) {
                    *w = 0;
                }
                if let Some(w) = row.get_mut(hold + 2) {
                    *w = 0;
                }
            }
        }

        // Taktgeber mit ihren gesammelten DMA-Anforderungen. C: `bbFindMotorPacer`
        let mut pacers: [(u8, u32); MAX_PORTS] = [(0, 0); MAX_PORTS];
        let mut pacer_count = 0usize;
        for p in ports.iter().take(port_count).flatten() {
            let source = timer::dma_source(p.pacer.channel);
            let mut found = false;
            for entry in pacers.iter_mut().take(pacer_count) {
                if entry.0 == p.pacer.tim {
                    entry.1 |= source;
                    found = true;
                    break;
                }
            }
            if !found {
                if let Some(entry) = pacers.get_mut(pacer_count) {
                    *entry = (p.pacer.tim, source);
                    pacer_count += 1;
                }
            }
        }

        let mut d = Self {
            mmio,
            buffers,
            ports,
            port_count,
            motors,
            bidirectional,
            telemetry_timeout_us,
            output_timeout_us,
            last_send_us: 0,
            failures: 0,
            pacers,
            pacer_count,
        };
        // C: `bbSwitchToOutput` je Motor; der Endzustand je Port ist der gleiche
        for row in 0..d.port_count {
            if !d.switch_to_output(row) {
                return None;
            }
        }
        Some(d)
    }

    /// Ein Durchgang von `bbTelemetryWait`: true, wenn alle Antworten da oder
    /// überfällig sind. `waited_us` zählt ab dem ersten Aufruf; über der
    /// Wartezeit wird der Empfang abgebrochen. Der Aufrufer fragt vor `reply`
    /// und `write` so lange.
    pub fn ready(&mut self, waited_us: u32) -> bool {
        let n = self.port_count;
        let pending = self
            .ports
            .iter()
            .take(n)
            .flatten()
            .any(|p| p.telemetry_pending);
        if !pending {
            return true;
        }
        if waited_us as i32 > self.telemetry_timeout_us as i32 {
            for p in self.ports.iter_mut().take(n).flatten() {
                if p.telemetry_pending {
                    p.telemetry_aborted = true;
                }
            }
            return true;
        }
        false
    }

    /// Abtastwerte und Bitnummer eines Motors, `None`: abgebrochen oder ohne
    /// Telemetrie. Vor `write` aufrufen, das den Abbruchvermerk aufräumt.
    /// C: die Lesezugriffe in `bbDecodeTelemetry`
    pub fn reply(&self, motor: usize) -> Option<(&[u16], u8)> {
        if !self.bidirectional {
            return None;
        }
        let motor = self.motors.get(motor).copied().flatten()?;
        let port = self.ports.get(motor.row).copied().flatten()?;
        if port.telemetry_aborted {
            return None;
        }
        // Puffer vor dem Lesen sichtbar machen
        compiler_fence(Ordering::SeqCst);
        let row = self.buffers.input.get(motor.row)?;
        Some((row.as_slice(), motor.pin))
    }

    /// Ein Paket je Motor: Puffer beschreiben, letzte Runde prüfen, Ströme
    /// starten. C: `bbUpdateInit`, `bbWriteInt` und `bbUpdateComplete`
    pub fn write(&mut self, packets: &[u16; MAX_MOTORS], now_us: u32) {
        let n = self.port_count;
        // Mittlere Wörter löschen. C: `bbUpdateInit` mit `bbOutputDataClear`
        for p in self.ports.iter().take(n).flatten() {
            if let Some(row) = self.buffers.output.get_mut(p.row) {
                for pos in 0..FRAME_BITS {
                    if let Some(w) = row.get_mut(pos * STATES + 1) {
                        *w = 0;
                    }
                }
            }
        }
        // Bits der Pakete setzen. C: `bbWriteInt` mit `bbOutputDataSet`
        for (i, motor) in self.motors.iter().enumerate() {
            let Some(motor) = motor else { continue };
            let packet = packets.get(i).copied().unwrap_or(0);
            let middle = if self.bidirectional {
                1u32 << motor.pin
            } else {
                1u32 << (motor.pin + 16)
            };
            if let Some(row) = self.buffers.output.get_mut(motor.row) {
                let mut value = packet;
                for pos in 0..FRAME_BITS {
                    if value & 0x8000 == 0 {
                        if let Some(w) = row.get_mut(pos * STATES + 1) {
                            *w |= middle;
                        }
                    }
                    value <<= 1;
                }
            }
        }
        // Puffer vor dem Start der Ströme sichtbar machen
        compiler_fence(Ordering::SeqCst);
        // Letzte Runde prüfen. C: `bbCheckLastFrame`
        for p in self.ports.iter_mut().take(n).flatten() {
            if self.bidirectional
                && p.direction == Direction::Output
                && p.output_pending
                && now_us.wrapping_sub(self.last_send_us) as i32 > self.output_timeout_us as i32
            {
                // Der Rahmen ist hängend: aufgeben, bevor der Interrupt ihn
                // als fertig meldet, und den Strom neu laden.
                p.output_pending = false;
                p.reinit_required = true;
            }
            if (p.telemetry_aborted || p.reinit_required) && !p.failure_counted {
                p.failure_counted = true;
                self.failures += 1;
            }
        }
        // Ströme starten. C: `bbUpdateComplete`
        for row in 0..n {
            let reinit = matches!(self.ports.get(row), Some(Some(p)) if p.reinit_required);
            if reinit {
                if let Some(Some(p)) = self.ports.get_mut(row) {
                    p.output_pending = false;
                }
                if !self.switch_to_output(row) {
                    continue;
                }
                if let Some(Some(p)) = self.ports.get_mut(row) {
                    p.reinit_required = false;
                }
            }
            let input =
                matches!(self.ports.get(row), Some(Some(p)) if p.direction == Direction::Input);
            if self.bidirectional && input && !self.switch_to_output(row) {
                // Strom hält nicht an: Pin bleibt Eingang, Paket entfällt
                continue;
            }
            if self.bidirectional {
                if let Some(Some(p)) = self.ports.get_mut(row) {
                    p.output_pending = true;
                }
            }
            let Some(p) = self.ports.get(row).copied().flatten() else {
                continue;
            };
            // Strom starten. C: `bbDMA_Cmd(ENABLE)`
            self.mmio.modify(p.pacer.stream.registers(), 0, 1);
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.failure_counted = false;
            }
        }
        // Zeitpunkt des Sendens merken. C: `lastSendUs = micros()`
        self.last_send_us = now_us;
        // Alle Kanäle eines Taktgebers in einem Zugriff. C: `bbTIM_DMACmd` je Pacer
        let pacer_count = self.pacer_count;
        for entry in self.pacers.iter().take(pacer_count) {
            self.mmio
                .modify(timer_base(entry.0) + timer::DIER, 0, entry.1);
        }
        // Abgebrochene Empfänge sind behandelt. C: `bbDecodeTelemetry` räumt auf
        for p in self.ports.iter_mut().take(n).flatten() {
            p.telemetry_aborted = false;
        }
    }

    /// Ein ausgelassener Takt (Befehlspause): nichts senden, nur den Abbruchvermerk aufräumen, damit
    /// eine verspätete Antwort im nächsten Takt zählt. Nach `reply` aufrufen, statt `write`.
    ///
    /// C: `bbDecodeTelemetry` räumt in jedem Takt auf, auch wenn `bbUpdateComplete` nichts sendet
    /// (dshot_bitbang.c:583-645)
    pub fn skip(&mut self) {
        for p in self.ports.iter_mut().flatten() {
            p.telemetry_aborted = false;
        }
    }

    /// Interrupt eines Stroms. C: `bbDMAIrqHandler`
    pub fn on_interrupt(&mut self, stream: Stream) {
        // Nur Fertig- oder Fehler-Merker interessieren. C: `bbDMAEventPending`
        if self.mmio.read(stream.status()) & (EVENTS << stream.shift()) == 0 {
            return;
        }
        let n = self.port_count;
        let mut row = None;
        for (r, p) in self.ports.iter().take(n).enumerate() {
            if matches!(p, Some(p) if p.pacer.stream == stream) {
                row = Some(r);
                break;
            }
        }
        let Some(row) = row else { return };
        let Some(p) = self.ports.get(row).copied().flatten() else {
            return;
        };
        // Strom und Anforderung aus. C: `bbDMA_Cmd(DISABLE)` und `bbTIM_DMACmd(DISABLE)`
        self.mmio.modify(stream.registers(), 1, 0);
        let source = timer::dma_source(p.pacer.channel);
        self.mmio
            .modify(timer_base(p.pacer.tim) + timer::DIER, source, 0);
        // Merker bedienen. C: `bbDMAServiceFlags`: nur TEIF bedeutet Abbruch
        let error = self.mmio.read(stream.status()) & (TEIF << stream.shift()) != 0;
        timer::clear_flags(&self.mmio, stream);
        if error {
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.reinit_required = true;
            }
            return;
        }
        if !self.bidirectional {
            return;
        }
        if p.direction == Direction::Input {
            // Empfang ist komplett. C: Zweig `direction == DSHOT_BITBANG_DIRECTION_INPUT`
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.telemetry_pending = false;
            }
            self.mmio.modify(stream.registers(), 1, 0);
        } else {
            if !p.output_pending {
                // Von `write` aufgegebenes Paket: keine Antwort aufzufangen
                return;
            }
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.output_pending = false;
            }
            self.switch_to_input(row);
            if let Some(Some(p)) = self.ports.get_mut(row) {
                p.telemetry_pending = true;
            }
            self.mmio
                .modify(timer_base(p.pacer.tim) + timer::DIER, 0, source);
        }
    }

    /// Zahl der gescheiterten Pakete. C: `debug[2]` in `bbCheckLastFrame`
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Wechsel zur Ausgabe. `false`: Der Strom hält nicht an, der Pin bleibt
    /// Eingang und das Paket entfällt. C: `bbSwitchToOutput`
    fn switch_to_output(&mut self, row: usize) -> bool {
        let Some(p) = self.ports.get(row).copied().flatten() else {
            return false;
        };
        let stream = p.pacer.stream;
        // Strom anhalten und warten, bevor irgendetwas umgebaut wird.
        // C: `bbDMA_Cmd(DISABLE)` und `bbDMAWaitStopped`
        if !timer::stop(&self.mmio, stream) {
            return false;
        }
        timer::clear_flags(&self.mmio, stream);
        if let Some(Some(p)) = self.ports.get_mut(row) {
            p.telemetry_pending = false;
        }
        // Ruhepegel vor dem Umschalten, als ganzes Wort nach BSRR. C-FIX(F-121)
        self.mmio.write(p.gpio + BSRR, p.idle_bsrr);
        // MODER in einem Zugriff für alle Pins des Ports.
        // C: `MODIFY_REG(gpio->MODER, gpioModeMask, gpioModeOutput)`
        self.mmio.modify(p.gpio + MODER, p.mode_mask, p.mode_output);
        // Strom mit den Ausgabe-Werten laden. C: `bbLoadDMARegs(dmaRegOutput)`
        let mar = match self.buffers.output.get(p.row) {
            Some(r) => core::ptr::from_ref(r).addr() as u32,
            None => 0,
        };
        load_stream(&self.mmio, stream, OUT_CR, OUTPUT_WORDS, p.gpio + BSRR, mar);
        // Periode für die Ausgabe. C: `ARR = outputARR`
        self.mmio.write(
            timer_base(p.pacer.tim) + timer::ARR,
            u32::from(p.output_arr),
        );
        if let Some(Some(p)) = self.ports.get_mut(row) {
            p.direction = Direction::Output;
        }
        true
    }

    /// Wechsel zum Empfang. C: `bbSwitchToInput`
    fn switch_to_input(&mut self, row: usize) {
        let Some(p) = self.ports.get(row).copied().flatten() else {
            return;
        };
        // MODER auf Eingang. C: `MODIFY_REG(gpio->MODER, gpioModeMask, gpioModeInput)`
        self.mmio.modify(p.gpio + MODER, p.mode_mask, 0);
        // Strom mit den Empfangs-Werten laden. C: `bbLoadDMARegs(dmaRegInput)`
        let mar = match self.buffers.input.get(p.row) {
            Some(r) => core::ptr::from_ref(r).addr() as u32,
            None => 0,
        };
        load_stream(
            &self.mmio,
            p.pacer.stream,
            IN_CR,
            INPUT_WORDS,
            p.gpio + IDR,
            mar,
        );
        // Zähler und Periode für den Empfang. C: `CNT = 0`, `ARR = inputARR`
        let base = timer_base(p.pacer.tim);
        self.mmio.write(base + timer::CNT, 0);
        self.mmio.write(base + timer::ARR, u32::from(p.input_arr));
        // Strom starten. C: `bbDMA_Cmd(ENABLE)`
        self.mmio.modify(p.pacer.stream.registers(), 0, 1);
        if let Some(Some(p)) = self.ports.get_mut(row) {
            p.direction = Direction::Input;
        }
    }
}
