// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/motor.c,
// src/main/drivers/dshot_command.c, src/main/drivers/dshot.c,
// src/platform/common/stm32/pwm_output_dshot_shared.c,
// src/platform/STM32/pwm_output_dshot.c und src/platform/STM32/dshot_bitbang.c
//! Motorausgabe über dem Treiber: Aus den Motorwerten des Mischers wird je Takt
//! ein DShot-Paket je Motor (Befehl aus der Warteschlange statt Wert,
//! Telemetriebit, Prüfsumme), das der Treiber sendet; die Antworten der Regler
//! werden ausgewertet und in der Telemetrie abgelegt. Das ist `motorWriteAll`
//! samt den DShot-Teilen darunter, ohne Interrupt-Verwaltung.

use bf_config::gen_pg::{MotorConfig, RpmFilterConfig};
use bf_config::pg::Config;
use bf_core::fc::MotorSpeeds;
use bf_drivers::dshot::{packet, MAX_THROTTLE};
use bf_drivers::dshot_bitbang::{Decoder, Edges, INVALID, NO_EDGE};
use bf_drivers::dshot_command::{
    CommandQueue, StreamingReady, DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE, DSHOT_CMD_MOTOR_STOP,
};
use bf_drivers::dshot_edges::DSHOT_TELEMETRY_INVALID;
use bf_drivers::dshot_telemetry::{
    DSHOT_TELEMETRY_TYPE_eRPM, Quality, Telemetry, DSHOT_TELEMETRY_TYPE_CURRENT,
    DSHOT_TELEMETRY_TYPE_STATE_EVENTS, DSHOT_TELEMETRY_TYPE_TEMPERATURE,
    DSHOT_TELEMETRY_TYPE_VOLTAGE,
};
use bf_hal_g4::dshot_port::{
    Buffers as G4Buffers, DmaChannel, DshotPort as G4Port, Setup as G4Setup,
};
use bf_hal_stm32::dshot_port::DshotPort;
use bf_hal_stm32::dshot_timer::DshotTimer;
use bf_hal_stm32::mmio::Mmio;
use bf_hal_stm32::motor::{Mode, Setup, Stream, MAX_MOTORS, MAX_PORTS};
use bf_msp::flight::EscView;

/// Antwort, die den EDT-Befehl "Extended Telemetry Enable" bestätigt.
/// C: `rawValue == 0x0E00` in `pwmTelemetryDecode` und `bbDecodeTelemetry`
const EDT_ENABLE_REPLY: u32 = 0x0E00;

/// Puffer der beiden Treiber; je nach Betriebsart wird nur einer benutzt.
/// C: `dshotDmaBuffer`/`dshotBurstDmaBuffer` und `bbOutputBuffer`/`bbInputBuffer`
#[derive(Default)]
pub struct Buffers {
    /// C: `dshotDmaBuffer` und `dshotBurstDmaBuffer`
    pub timer: bf_hal_stm32::dshot_timer::Buffers,
    /// C: `bbOutputBuffer` und `bbInputBuffer`
    pub port: bf_hal_stm32::dshot_port::Buffers,
}

/// Was über den Treiber der Ports bekannt sein muss; F4 und G4 haben je einen eigenen.
pub trait PortDriver {
    /// Strom oder Kanal des DMA
    type Dma;
    /// C: `bbTelemetryWait` (dshot_bitbang.c:531)
    fn ready(&mut self, waited_us: u32) -> bool;
    /// Abtastwerte und Bit der Antwort eines Motors
    fn reply(&self, motor: usize) -> Option<(&[u16], u8)>;
    fn write(&mut self, packets: &[u16; MAX_MOTORS], now_us: u32);
    /// Dieser Takt sendet nichts.
    fn skip(&mut self);
    fn on_interrupt(&mut self, dma: Self::Dma);
}

macro_rules! port_driver {
    ($driver:ident, $dma:ty) => {
        impl<M: Mmio> PortDriver for $driver<M> {
            type Dma = $dma;
            fn ready(&mut self, waited_us: u32) -> bool {
                $driver::ready(self, waited_us)
            }
            fn reply(&self, motor: usize) -> Option<(&[u16], u8)> {
                $driver::reply(self, motor)
            }
            fn write(&mut self, packets: &[u16; MAX_MOTORS], now_us: u32) {
                $driver::write(self, packets, now_us);
            }
            fn skip(&mut self) {
                $driver::skip(self);
            }
            fn on_interrupt(&mut self, dma: $dma) {
                $driver::on_interrupt(self, dma);
            }
        }
    };
}
port_driver!(DshotPort, Stream);
port_driver!(G4Port, DmaChannel);

/// Ein Takt der Ausgabe und ihre Interrupts, je Treiber
#[allow(private_interfaces)]
pub trait MotorDriver {
    type Dma;
    fn ready(&mut self, waited_us: u32) -> bool;
    fn step(&mut self, core: &mut Core, values: &[f32; MAX_MOTORS], stop: bool, now_us: u32);
    fn on_interrupt(&mut self, dma: Self::Dma, now_us: u32);
}

/// Abtastwerte einer Antwort. C: `DSHOT_BB_PORT_IP_BUF_LENGTH`
const REPLY_SAMPLES: usize = 140;

/// Je Motor: Platz in `Core::edges` und Bit
type Replies = [Option<(u8, u8)>; MAX_MOTORS];

#[allow(private_interfaces)]
impl<P: PortDriver> MotorDriver for P {
    type Dma = P::Dma;
    fn ready(&mut self, waited_us: u32) -> bool {
        PortDriver::ready(self, waited_us)
    }
    fn step(&mut self, core: &mut Core, values: &[f32; MAX_MOTORS], stop: bool, now_us: u32) {
        let packets = core.packets(values, stop);
        let send = core.send_allowed();
        // Antworten vor `write` sichern, das den Abbruchvermerk aufräumt und den Empfangspuffer freigibt.
        // C dekodiert hier ganz und sendet erst danach; der nächste Takt wartet dann entsprechend länger
        // auf die Antworten (`bbTelemetryWait`). Ausgewertet wird darum erst nach dem Senden.
        core.scan_ports(self);
        if send {
            self.write(&packets, now_us);
        } else {
            self.skip();
        }
    }
    fn on_interrupt(&mut self, dma: P::Dma, _now_us: u32) {
        PortDriver::on_interrupt(self, dma);
    }
}

/// Der Treiber, der die Bits auf die Leitung bringt. Es wird immer nur eine
/// Variante gebaut; ein `Box` ist in Firmware-Crates verboten, darum steht
/// der grössere Treiber direkt im Enum.
#[allow(clippy::large_enum_variant)]
pub enum Driver<M: Mmio> {
    /// C: `dmaMotors` mit `dmaMotorTimers` (`dshotPwmDevInit`)
    Timer(DshotTimer<M>),
    /// C: `bbPorts` mit `bbPacers` und `bbMotors` (`dshotBitbangDevInit`)
    Port(DshotPort<M>),
}

#[allow(private_interfaces)]
impl<M: Mmio> MotorDriver for Driver<M> {
    type Dma = Stream;
    fn ready(&mut self, waited_us: u32) -> bool {
        match self {
            Driver::Timer(_) => true,
            Driver::Port(p) => p.ready(waited_us),
        }
    }
    fn step(&mut self, core: &mut Core, values: &[f32; MAX_MOTORS], stop: bool, now_us: u32) {
        match self {
            Driver::Timer(t) => {
                // C wertet beim Timer zuerst die Antworten aus
                let mut out = [None; MAX_MOTORS];
                if !t.replies(now_us, &mut out) {
                    // Totzeit nach dem Umschalten auf Empfang: nichts
                    // auswerten, nichts senden. C-FIX(F-120)
                    return;
                }
                core.store_replies(&out, now_us);
                let packets = core.packets(values, stop);
                if !core.send_allowed() {
                    // Befehlspause: Werte und Telemetrieanforderungen sind
                    // schon verbraucht wie in C, gesendet wird nichts
                    return;
                }
                let _ = t.write(&packets, now_us);
            }
            Driver::Port(p) => p.step(core, values, stop, now_us),
        }
    }
    fn on_interrupt(&mut self, stream: Stream, now_us: u32) {
        match self {
            Driver::Timer(t) => t.on_interrupt(stream, now_us),
            Driver::Port(p) => p.on_interrupt(stream),
        }
    }
}

/// Zustand über dem Treiber: Warteschlange, Bereitschaft, Telemetrie und die
/// je Motor gespeicherten Werte. Entspricht den Modulvariablen in C
/// (`commandQueue`, `dshotTelemetryState`, `protocolControl` je Motor).
struct Core {
    /// C: `commandQueue` mit `commandQueueHead`/`commandQueueTail`
    queue: CommandQueue,
    /// C: das statische `firstCommand` in `dshotStreamingCommandsAreEnabled`
    streaming: StreamingReady,
    /// C: `dshotTelemetryState`; ohne `dev_useDshotTelemetry` nicht vorhanden
    telemetry: Option<Telemetry>,
    /// Decoder für die Abtastwerte des Port-Treibers, einer je Motor.
    /// C: die statischen Variablen in `decode_bb_bitband`
    decoders: [Decoder; MAX_MOTORS],
    /// Pegelwechsel je Port aus dem laufenden Takt
    edges: [Edges<REPLY_SAMPLES>; MAX_PORTS],
    /// Gesicherte, noch nicht ausgewertete Antworten
    replies: Replies,
    /// C: `dshotTelemetryQuality`
    quality: [Quality; MAX_MOTORS],
    /// Zuletzt geschriebener Wert je Motor. C: `protocolControl.value`
    last_values: [u16; MAX_MOTORS],
    /// Telemetrieanforderung je Motor. C: `protocolControl.requestTelemetry`
    request: [bool; MAX_MOTORS],
    /// Zahl der Motoren. C: `motorDevice.count`/`dshotMotorCount`
    count: usize,
    /// Der Regler antwortet auf derselben Leitung. C: `useDshotTelemetry`
    bidirectional: bool,
    /// C: `motorDevice.enabled`
    enabled: bool,
    /// C: `motorDevice.motorEnableTimeMs`
    enabled_at_ms: u32,
}

impl Core {
    /// «Motoren ruhen»: Der zuletzt geschriebene Wert aller Motoren ist 0, der
    /// Wert schliesst einen ersetzenden Befehl ein und gilt schon als
    /// geschrieben, wenn danach das Senden ausgelassen wird.
    ///
    /// C: src/main/drivers/dshot_command.c:139 (allMotorsAreIdle) mit
    /// src/platform/common/stm32/pwm_output_dshot_shared.c:77 (pwmDshotIsMotorIdle)
    /// und src/platform/common/stm32/dshot_bitbang_shared.c:51 (bbDshotIsMotorIdle)
    fn motors_idle(&self) -> bool {
        self.last_values.iter().take(self.count).all(|&v| v == 0)
    }

    /// Ob dieser Takt gesendet wird: leere Warteschlange immer, sonst entscheidet
    /// `dshotCommandOutputIsEnabled` mit den Werten dieses Takts.
    ///
    /// C: src/platform/STM32/pwm_output_dshot.c:153 (pwmCompleteDshotMotorUpdate)
    /// und src/platform/STM32/dshot_bitbang.c:722 (bbUpdateComplete)
    fn send_allowed(&mut self) -> bool {
        if self.queue.is_empty() {
            return true;
        }
        let idle = self.motors_idle();
        self.queue.output_enabled(idle)
    }

    /// Pakete für diesen Takt: Wert je Motor (mit `C-FIX(F-123)`-Stopp),
    /// ersetzender Befehl aus der Warteschlange, Telemetriebit und Prüfsumme.
    /// Die Telemetrieanforderung gilt für ein Paket und ist danach gelöscht,
    /// auch wenn das Senden danach ausgelassen wird (C räumt sie in
    /// `prepareDshotPacket` ab, das vor der Befehlsprüfung läuft).
    ///
    /// C: src/platform/common/stm32/pwm_output_dshot_shared.c:112 (pwmWriteDshotInt),
    /// src/platform/STM32/dshot_bitbang.c:647 (bbWriteInt) und
    /// src/main/drivers/dshot.c:123 (prepareDshotPacket)
    fn packets(&mut self, values: &[f32; MAX_MOTORS], stop: bool) -> [u16; MAX_MOTORS] {
        let mut packets = [0u16; MAX_MOTORS];
        let processing = self.queue.is_processing();
        for i in 0..self.count {
            let Some(&v) = values.get(i) else { break };
            let mut value = if stop { 0 } else { lrintf(v) as u16 };
            // Steht ein Befehl an, ersetzt er den Wert; ist er nicht 0, wird
            // Telemetrie angefordert. C: `dshotCommandIsProcessing` in writeInt
            if processing {
                let cmd = self.queue.current(i);
                value = u16::from(cmd);
                if cmd != DSHOT_CMD_MOTOR_STOP {
                    if let Some(r) = self.request.get_mut(i) {
                        *r = true;
                    }
                }
            }
            if let Some(slot) = self.last_values.get_mut(i) {
                *slot = value;
            }
            let req = self.request.get(i).copied().unwrap_or(false);
            if let Some(slot) = packets.get_mut(i) {
                *slot = packet(value, req, self.bidirectional);
            }
            // C: `pcb->requestTelemetry = false` in prepareDshotPacket
            if let Some(r) = self.request.get_mut(i) {
                *r = false;
            }
        }
        packets
    }

    /// Antworten des Timer-Treibers in der Telemetrie ablegen. Ungültige und
    /// fehlende Antworten ändern den Rohwert nicht. Läuft vor dem Senden, die
    /// Warteschlange ist daher noch unverändert (C wertet beim Timer zuerst aus).
    ///
    /// C: src/platform/common/stm32/pwm_output_dshot_shared.c:265 (pwmTelemetryDecode)
    fn store_replies(&mut self, out: &[Option<u32>; MAX_MOTORS], now_us: u32) {
        let Some(tel) = self.telemetry.as_mut() else {
            return;
        };
        for i in 0..self.count {
            let Some(v) = out.get(i).copied().flatten() else {
                continue;
            };
            if let Some(quality) = self.quality.get_mut(i) {
                quality.update(v != DSHOT_TELEMETRY_INVALID, now_us / 1000);
            }
            if v == DSHOT_TELEMETRY_INVALID {
                continue;
            }
            if let Some(m) = tel.motors.get_mut(i) {
                if v == EDT_ENABLE_REPLY
                    && self.queue.current(i) == DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE
                {
                    m.types = 1 << DSHOT_TELEMETRY_TYPE_STATE_EVENTS;
                } else {
                    m.raw = v as u16;
                }
            }
        }
        // C: `rawValueState = DSHOT_RAW_VALUE_STATE_NOT_PROCESSED`
        tel.pending = true;
    }

    /// Pegelwechsel aus den Empfangspuffern übernehmen; je Motor der Platz in `edges` und sein Bit.
    /// Motoren am selben Port teilen sich die Abtastwerte: einmal lesen genügt.
    fn scan_ports(&mut self, port: &impl PortDriver) {
        let Some(tel) = self.telemetry.as_mut() else {
            return;
        };
        self.replies = [None; MAX_MOTORS];
        let mut slots = self.edges.iter_mut().enumerate();
        for i in 0..self.count {
            if self.replies.get(i).is_none_or(Option::is_some) {
                continue;
            }
            let Some((samples, _)) = port.reply(i) else {
                continue;
            };
            let Some((slot, edges)) = slots.next() else {
                break;
            };
            let mut mask = 0;
            for (k, reply) in self.replies.iter_mut().enumerate().take(self.count).skip(i) {
                if let Some((_, bit)) = port.reply(k).filter(|(s, _)| core::ptr::eq(*s, samples)) {
                    mask |= 1u16 << (bit & 15);
                    *reply = Some((slot as u8, bit));
                }
            }
            edges.scan(samples, mask);
        }
        // C: `rawValueState = DSHOT_RAW_VALUE_STATE_NOT_PROCESSED`
        tel.pending = true;
    }

    /// Die nächste gesicherte Antwort dekodieren und in der Telemetrie ablegen. `false`: keine mehr da.
    ///
    /// C: src/platform/STM32/dshot_bitbang.c:583 (bbDecodeTelemetry)
    fn decode_next(&mut self, now_us: u32) -> bool {
        let Some((i, (slot, bit))) = self
            .replies
            .iter_mut()
            .enumerate()
            .find_map(|(i, reply)| Some((i, reply.take()?)))
        else {
            return false;
        };
        let (Some(tel), Some(decoder), Some(edges)) = (
            self.telemetry.as_mut(),
            self.decoders.get_mut(i),
            self.edges.get(usize::from(slot)),
        ) else {
            return true;
        };
        let v = decoder.decode_edges(now_us, edges, bit);
        // Fehlende (NO_EDGE) und ungültige Antworten ändern den Rohwert nicht
        if v == NO_EDGE {
            return true;
        }
        if let Some(quality) = self.quality.get_mut(i) {
            quality.update(v != INVALID, now_us / 1000);
        }
        if v == INVALID {
            return true;
        }
        if let Some(m) = tel.motors.get_mut(i) {
            if v == EDT_ENABLE_REPLY && self.queue.current(i) == DSHOT_CMD_EXTENDED_TELEMETRY_ENABLE
            {
                m.types = 1 << DSHOT_TELEMETRY_TYPE_STATE_EVENTS;
            } else {
                m.raw = v as u16;
            }
        }
        true
    }
}

/// Motorausgabe über dem Treiber. C: `motorDevice` mit der DShot-VTable
pub struct MotorOut<D> {
    driver: D,
    core: Core,
}

impl<M: Mmio> MotorOut<Driver<M>> {
    /// Richtet den Treiber ein, sendet nichts. `None`: Treiber lässt sich nicht
    /// einrichten. Danach ausgeschaltet, sendet nichts.
    ///
    /// C: src/main/drivers/motor.c:299 (motorDevInit) mit
    /// src/platform/common/stm32/dshot_dpwm.c (dshotPwmDevInit) und
    /// src/platform/STM32/dshot_bitbang.c (dshotBitbangDevInit)
    pub fn new(
        mmio: M,
        setup: &Setup,
        count: usize,
        cfg: &Config,
        pid_loop_us: u32,
        buffers: &'static mut Buffers,
    ) -> Option<Self> {
        let Buffers { timer, port } = buffers;
        let driver = match setup.mode {
            Mode::Port => {
                // Pins sofort als Ausgang auf low. C: `dshotBitbangDevInit`,
                // C-FIX(F-119)
                DshotPort::hold_low(&mmio, setup);
                DshotPort::new(mmio, setup, port).map(Driver::Port)
            }
            _ => DshotTimer::new(mmio, setup, timer).map(Driver::Timer),
        }?;
        Some(Self::from_driver(
            driver,
            count,
            cfg,
            pid_loop_us,
            setup.bidirectional,
        ))
    }
}

impl<M: Mmio> MotorOut<G4Port<M>> {
    /// Wie `new`, für den G4: nur der Port-Treiber.
    pub fn with_port(
        mmio: M,
        setup: &G4Setup,
        count: usize,
        cfg: &Config,
        pid_loop_us: u32,
        buffers: &'static mut G4Buffers,
    ) -> Option<Self> {
        // C-FIX(F-119)
        G4Port::hold_low(&mmio, setup);
        let driver = G4Port::new(mmio, setup, buffers)?;
        Some(Self::from_driver(
            driver,
            count,
            cfg,
            pid_loop_us,
            setup.bidirectional,
        ))
    }
}

impl<D: MotorDriver> MotorOut<D> {
    fn from_driver(
        driver: D,
        count: usize,
        cfg: &Config,
        pid_loop_us: u32,
        bidirectional: bool,
    ) -> Self {
        let count = count.min(MAX_MOTORS);
        let m = cfg.get::<MotorConfig>();
        // C: `useDshotTelemetry` aus `motorConfig()->dev`; die Telemetrie ist
        // nur vorhanden, wenn sie konfiguriert ist
        let telemetry = if m.dev_useDshotTelemetry != 0 {
            let rpm = cfg.get::<RpmFilterConfig>();
            Some(Telemetry::new(
                count,
                m.motorPoleCount,
                m.dev_useDshotEdt,
                rpm.rpm_filter_lpf_hz,
                pid_loop_us,
            ))
        } else {
            None
        };
        Self {
            driver,
            core: Core {
                queue: CommandQueue::new(pid_loop_us),
                streaming: StreamingReady::default(),
                telemetry,
                decoders: core::array::from_fn(|_| Decoder::default()),
                edges: [const { Edges::new() }; MAX_PORTS],
                replies: [None; MAX_MOTORS],
                quality: [Quality::default(); MAX_MOTORS],
                last_values: [0; MAX_MOTORS],
                request: [false; MAX_MOTORS],
                count,
                bidirectional,
                enabled: false,
                enabled_at_ms: 0,
            },
        }
    }

    /// C: src/main/drivers/motor.c:360 (motorEnable): eingeschaltet und die
    /// Einschaltzeit für `commands_ready` gemerkt
    pub fn enable(&mut self, now_ms: u32) {
        self.core.enabled = true;
        self.core.enabled_at_ms = now_ms;
    }

    /// C: src/main/drivers/motor.c:353 (motorDisable): ausgeschaltet, Zeit 0
    pub fn disable(&mut self) {
        self.core.enabled = false;
        self.core.enabled_at_ms = 0;
    }

    /// C: src/main/drivers/motor.c:378 (motorIsEnabled)
    pub fn is_enabled(&self) -> bool {
        self.core.enabled
    }

    /// Vor `write` wiederholt fragen, `waited_us` ab dem ersten Aufruf. Beim
    /// Timer immer true. C: src/platform/STM32/dshot_bitbang.c:531 (bbTelemetryWait)
    pub fn ready(&mut self, waited_us: u32) -> bool {
        self.driver.ready(waited_us)
    }

    /// Ein Takt. Ausgeschaltet passiert nichts, auch keine Registerzugriffe.
    /// Beim Timer erst die Antworten des letzten Pakets auswerten, dann senden;
    /// beim Port-Treiber erst senden (beziehungsweise die Befehlsprüfung), dann
    /// die Antworten dekodieren, wie in C `motorWriteAll`.
    ///
    /// C: src/main/drivers/motor.c:79 (motorWriteAll)
    pub fn write(&mut self, values: &[f32; MAX_MOTORS], now_us: u32) {
        self.send(values, now_us);
        while self.decode_next(now_us) {}
    }

    /// Eine Antwort des letzten Takts auswerten, `false`: fertig. Nach [`Self::send`] aufrufen; zwischen den
    /// Aufrufen darf der DMA-Interrupt laufen, damit das Umschalten auf Empfang nicht warten muss.
    pub fn decode_next(&mut self, now_us: u32) -> bool {
        self.core.decode_next(now_us)
    }

    /// Nur senden und die Antworten des letzten Takts sichern.
    pub fn send(&mut self, values: &[f32; MAX_MOTORS], now_us: u32) {
        if !self.core.enabled {
            return;
        }
        // C-FIX(F-123): Ist einer der Werte nicht endlich oder ausserhalb
        // 0 bis 2047, gilt für alle Motoren dieses Takts 0 (Stopp)
        let mut stop = false;
        for v in values.iter().take(self.core.count) {
            if !v.is_finite() || *v < 0.0 || *v > f32::from(MAX_THROTTLE) {
                stop = true;
                break;
            }
        }
        self.driver.step(&mut self.core, values, stop, now_us);
    }

    /// Befehl in die Warteschlange stellen (nur inline). `motor` 255 = alle.
    /// `false`: nicht angenommen (Bereitschaft, Befehlswert oder Warteschlange).
    ///
    /// C: src/main/drivers/dshot_command.c:185 (dshotCommandWrite, DSHOT_CMD_TYPE_INLINE)
    pub fn command(&mut self, motor: u8, command: u8, now_ms: u32) -> bool {
        let enabled = self
            .core
            .streaming
            .check(now_ms, self.core.enabled_at_ms, self.core.enabled);
        let idle = self.core.motors_idle();
        self.core
            .queue
            .write(motor, self.core.count, command, enabled, idle)
    }

    /// C: src/main/drivers/dshot_command.c:150 (dshotStreamingCommandsAreEnabled)
    pub fn commands_ready(&mut self, now_ms: u32) -> bool {
        self.core
            .streaming
            .check(now_ms, self.core.enabled_at_ms, self.core.enabled)
    }

    /// Telemetriebit im nächsten Paket. C: src/main/drivers/motor.c:135
    /// (motorRequestTelemetry) mit pwmDshotRequestTelemetry/bbDshotRequestTelemetry
    pub fn request_telemetry(&mut self, motor: usize) {
        if motor >= self.core.count {
            return;
        }
        if let Some(r) = self.core.request.get_mut(motor) {
            *r = true;
        }
    }

    /// Interrupt eines DMA-Stroms. C: src/platform/STM32/pwm_output_dshot.c
    /// (motor_DMA_IRQHandler) und src/platform/STM32/dshot_bitbang.c (bbDMAIrqHandler)
    pub fn on_interrupt(&mut self, dma: D::Dma, now_us: u32) {
        self.driver.on_interrupt(dma, now_us);
    }

    /// Neue Antworten auswerten und die Drehzahlen herausgeben; `None` ohne `dev_useDshotTelemetry`.
    /// C: src/main/drivers/dshot.c:264 (updateDshotTelemetry)
    pub fn speeds(&mut self) -> Option<MotorSpeeds> {
        let count = self.core.count.min(MAX_MOTORS);
        let telemetry = self.core.telemetry.as_mut()?;
        telemetry.update();
        let mut hz = [0.0; MAX_MOTORS];
        for (out, motor) in hz.iter_mut().zip(&telemetry.motors).take(count) {
            *out = motor.frequency_hz;
        }
        Some(MotorSpeeds {
            hz,
            count: count as u8,
            min_hz: telemetry.min_frequency_hz,
            average_rpm: telemetry.rpm_average,
            all_active: telemetry.all_active(),
        })
    }

    /// Die Werte für `MSP_MOTOR_TELEMETRY`; ohne Telemetrie bleibt `out` unverändert.
    /// C: src/main/msp/msp.c:1331
    pub fn esc_views(&self, out: &mut [EscView; MAX_MOTORS]) {
        let Some(telemetry) = self.core.telemetry.as_ref() else {
            return;
        };
        let motors = telemetry.motors.iter().zip(&self.core.quality);
        for (view, (motor, quality)) in out.iter_mut().zip(motors).take(self.core.count) {
            // Erweiterte Werte nur, wenn der Regler sie schon gemeldet hat
            let value = |kind: u8| {
                let data = motor.data.get(usize::from(kind)).copied().unwrap_or(0);
                if motor.types & (1 << kind) != 0 {
                    data
                } else {
                    0
                }
            };
            *view = EscView {
                rpm: libm::rintf(motor.rpm) as u32,
                invalid_percent: quality
                    .invalid_percent(motor.types & (1 << DSHOT_TELEMETRY_TYPE_eRPM) != 0)
                    as u16,
                temperature: value(DSHOT_TELEMETRY_TYPE_TEMPERATURE) as u8,
                voltage: value(DSHOT_TELEMETRY_TYPE_VOLTAGE) >> 2,
                current: value(DSHOT_TELEMETRY_TYPE_CURRENT),
            };
        }
    }

    /// Telemetrie-Zustand; `None` ohne `dev_useDshotTelemetry`.
    /// C: `dshotTelemetryState` (src/main/drivers/dshot.c)
    pub fn telemetry(&mut self) -> Option<&mut Telemetry> {
        self.core.telemetry.as_mut()
    }
}

/// `lrintf` aus C: Rundung zur nächsten ganzen Zahl, bei Gleichstand zur
/// geraden. `bf-fw-stm32` hat keine `libm`-Abhängigkeit und `no_std` kennt
/// `f32::round_ties_even` nicht; nach der F-123-Prüfung sind die Werte
/// endlich und in 0 bis 2047, daher genügt die Fallunterscheidung für
/// nichtnegative Werte. C: src/platform/common/stm32/dshot_dpwm.c (dshotWrite
/// mit `lrintf`) und src/platform/STM32/dshot_bitbang.c:679 (bbWrite)
fn lrintf(value: f32) -> i32 {
    let trunc = value as i32; // gegen 0 abgeschnitten, bei value >= 0 die Untergrenze
    let frac = value - trunc as f32;
    if frac > 0.5 || (frac == 0.5 && trunc % 2 != 0) {
        trunc + 1
    } else {
        trunc
    }
}
