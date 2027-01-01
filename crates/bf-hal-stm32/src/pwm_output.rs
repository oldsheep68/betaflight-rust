// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/pwm_output_hw.c
//! Analoge Motorprotokolle (PWM, Oneshot, Multishot, Brushed) und Servos.

use crate::mmio::Mmio;
use crate::motor::{timer_base, Line, MAX_MOTORS};
use crate::timer::{self, PullTo};

/// C: `motorProtocolTypes_e` 0 bis 4
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Analog {
    Pwm,
    Oneshot125,
    Oneshot42,
    Multishot,
    Brushed,
}

impl Analog {
    /// `None`: digital oder abgeschaltet
    pub fn from_config(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::Pwm,
            1 => Self::Oneshot125,
            2 => Self::Oneshot42,
            3 => Self::Multishot,
            4 => Self::Brushed,
            _ => return None,
        })
    }

    /// Kürzester Puls und Spanne in Sekunden
    fn pulse(self) -> (f32, f32) {
        match self {
            Self::Pwm => (1e-3, 1e-3),
            Self::Oneshot125 => (125e-6, 125e-6),
            Self::Oneshot42 => (42e-6, 42e-6),
            Self::Multishot => (5e-6, 20e-6),
            Self::Brushed => (0.0, 0.0),
        }
    }
}

/// C: `pwmOutputPort_t`
#[derive(Clone, Copy, Debug, PartialEq)]
struct Port {
    line: Line,
    scale: f32,
    offset: f32,
    /// Erster Motor an diesem Timer. C: `forceOverflow`
    first: bool,
}

/// C: `pwmMotors` mit `motorPwmVTable`
pub struct PwmMotors<M: Mmio> {
    mmio: M,
    ports: [Option<Port>; MAX_MOTORS],
    continuous: bool,
}

/// C: `lrintf`, hier nur für Werte im Bereich der Timer
fn round(v: f32) -> u32 {
    libm::rintf(v) as i32 as u32
}

/// C: `pwmOutputConfig`
fn configure(m: &impl Mmio, line: &Line, hz: u32, period: u32, value: u32) {
    let prescaler = (line.clock_hz / hz.max(1)).wrapping_sub(1);
    timer::pin_to_timer(m, line, false, PullTo::None);
    timer::enable_clock(m, line.tim);
    timer::time_base(m, line.tim, prescaler as u16, period.wrapping_sub(1) as u16);
    timer::output_channel(m, line, false, value);
    timer::enable_outputs(m, line.tim);
    m.modify(timer_base(line.tim) + timer::CR1, 0, timer::CEN);
    m.write(timer::ccr(line.tim, line.channel), 0);
}

impl<M: Mmio> PwmMotors<M> {
    /// `rate_hz`: `motorPwmRate`; `continuous`: `useContinuousUpdate`; `idle`: Vergleichswert beim Einrichten.
    ///
    /// C: `motorPwmDevInit`
    pub fn new(
        mmio: M,
        lines: &[Option<Line>; MAX_MOTORS],
        protocol: Analog,
        rate_hz: u16,
        continuous: bool,
        idle: u16,
    ) -> Self {
        let own_rate = matches!(protocol, Analog::Pwm | Analog::Brushed);
        let continuous = continuous || own_rate;
        let idle = if own_rate { 0 } else { idle };
        let (min, span) = protocol.pulse();
        let mut ports = [None; MAX_MOTORS];
        let mut used = 0u16;
        for (port, line) in ports.iter_mut().zip(lines) {
            let Some(line) = line else { continue };
            let rate = if continuous {
                u32::from(rate_hz).max(1)
            } else {
                libm::ceilf(1.0 / ((min + span) * 4.0)) as u32
            };
            let hz = line.clock_hz / (line.clock_hz / rate).div_ceil(0x1_0000).max(1);
            let period = if continuous { hz / rate } else { 0xFFFF };
            let ticks = if protocol == Analog::Brushed {
                period as f32
            } else {
                span * hz as f32
            };
            let scale = ticks / 1000.0;
            configure(&mmio, line, hz, period, idle.into());
            *port = Some(Port {
                line: *line,
                scale,
                offset: min * hz as f32 - scale * 1000.0,
                first: used & 1 << (line.tim & 15) == 0,
            });
            used |= 1 << (line.tim & 15);
        }
        Self {
            mmio,
            ports,
            continuous,
        }
    }

    /// Werte 1000 bis 2000. C: `pwmWriteStandard`
    pub fn write(&mut self, values: &[f32; MAX_MOTORS]) {
        for (port, value) in self.ports.iter().zip(values) {
            if let Some(p) = port {
                let ticks = round(value * p.scale + p.offset);
                self.mmio
                    .write(timer::ccr(p.line.tim, p.line.channel), ticks);
            }
        }
    }

    /// Einzelpuls auslösen, danach bleibt die Leitung bis zum nächsten `write` in Ruhe. C: `pwmCompleteMotorUpdate`
    pub fn complete(&mut self) {
        if self.continuous {
            return;
        }
        for p in self.ports.iter().flatten() {
            if p.first {
                self.mmio.modify(timer_base(p.line.tim) + timer::EGR, 0, 1);
            }
            self.mmio.write(timer::ccr(p.line.tim, p.line.channel), 0);
        }
    }

    /// Keine Pulse mehr. C: `pwmShutdownPulsesForAllMotors`
    pub fn stop(&mut self) {
        for p in self.ports.iter().flatten() {
            self.mmio.write(timer::ccr(p.line.tim, p.line.channel), 0);
        }
    }
}

/// C: `servos` mit `servoDevInit` und `servoWrite`
pub struct Servos<M: Mmio> {
    mmio: M,
    lines: [Option<Line>; 8],
}

impl<M: Mmio> Servos<M> {
    /// C: `servoDevInit`
    pub fn new(mmio: M, lines: &[Option<Line>; 8], center_us: u16, rate_hz: u16) -> Self {
        for line in lines.iter().flatten() {
            let period = 1_000_000 / u32::from(rate_hz).max(1);
            configure(&mmio, line, 1_000_000, period, center_us.into());
        }
        Self {
            mmio,
            lines: *lines,
        }
    }

    /// Pulsdauer in µs. C: `servoWrite`
    pub fn write(&mut self, index: usize, us: f32) {
        if let Some(line) = self.lines.get(index).copied().flatten() {
            self.mmio
                .write(timer::ccr(line.tim, line.channel), round(us));
        }
    }
}
