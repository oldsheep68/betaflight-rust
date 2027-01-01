// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/fc/core.c, src/main/fc/tasks.c
//! T-1730: Hauptschleife — Gyro, Filter, Regler, Empfänger und Lage im
//! Scheduler (REQ-MOT-002).
//!
//! Simulierte Uhr (jeder `cycles()`-Aufruf kostet 17 Takte, `micros()`/
//! `millis()` lesen nur; Takt- und µs-Zähler wrappen unabhängig wie auf
//! echter Hardware, s. `SimClock`), simulierte Hardware mit wählbarer
//! Gyrorate (3200 und 8000 Hz) und Ausführungszeiten, CRSF-Bytes aus
//! `bf_oracle_fc::flight::crsf_rc_frame`, Konfiguration `test_config`.
//!
//! Der Vergleich `arm_fly_disarm` fährt denselben Ablauf zweimal: einmal
//! durch `Fc` im Scheduler, einmal als Wiedergabe derselben äußeren
//! Eingänge direkt über `Flight` (eigener Gyro, eigene Beschleunigung).
//! Die Wiedergabe rekonstruiert aus dem Ereignisprotokoll der Hardware
//! jeden Aufruf, den `Fc` an `Flight` macht, und fordert bitgleiche
//! Motorwerte — so ist jede abweichende Verdrahtung (falscher Gyro-Wert,
//! falsche Umgebung, falsche Reihenfolge) sichtbar.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use bf_config::gen_pg::{
    AccelerometerConfig as PgAccelerometerConfig, AdjustmentRanges, BatteryConfig, BatteryProfiles,
    BeeperConfig, ControlRateProfiles, CurrentSensorADCConfig, FeatureConfig, Flight3DConfig,
    MixerConfig, ModeActivationConditions, MotorConfig, OsdConfig, OsdElementConfig, PidProfiles,
    PinioBoxConfig, RxConfig, SchedulerConfig, SystemConfig, VcdProfile, VtxConfig,
    VtxSettingsConfig, VtxTableConfig,
};
use bf_config::pg::{find, Config, PgState};
use bf_core::fc::{id, Fc, FcHw, MotorSpeeds, Sample, Screen, TASKS};
use bf_core::flight::{ArmingLocks, ConfigChange, Env, Flight, Order};
use bf_core::osd::OsdTask;
use bf_core::osd_screen::OsdScreen;
use bf_core::pilot::PilotChange;
use bf_core::power::{Analog, PowerTasks};
use bf_core::rc_controls::throttle_percent;
use bf_core::sched::run::GyroSync;
use bf_core::sched::Scheduler;
use bf_core::vtx::{port_settings, Report, VtxRequest};
use bf_flight::dyn_notch::DynNotchConfig;
use bf_flight::imu_update::AccInput;
use bf_flight::motor_range::{dshot_to_external, is_dshot};
use bf_flight::rpm_filter::{MotorRpm, RpmFilterConfig};
use bf_flight::shared::{disable, feature, rc_norm_to_us, sensor, BoxId};
use bf_hal_api::clock::Clock;
use bf_hal_api::serial::Serial;
use bf_hal_api::spi::SpiDevice;
use bf_io::osd::item;
use bf_msp::flight::FlightView;
use bf_oracle_fc::flight::{crsf_rc_frame, test_config, IDLE};
use bf_oracle_fc::spi::{OsdChip, SimSpi};
use bf_sensors::acceleration::Acceleration;
use bf_sensors::alignment::{
    matrix_from_decidegrees, BoardAlignment, SensorAlign, SensorOrientation,
};
use bf_sensors::gyro::{Gyro, GyroSetup};
use bf_sensors::gyro_config::{
    board_alignment_degrees, AccelerometerConfig, GyroConfig, GyroDeviceConfig,
};

/// Takte je Mikrosekunde wie in `sched_trace.rs` (F405).
const CYCLES_PER_US: u32 = 168;
/// CRSF-Rahmen alle 4 ms (250 Hz) wie in `tests/flight.rs`.
const FRAME_US: u32 = 4_000;
/// ACC-Abtastrate der Simulation; der ACC-Task läuft mit dem tasks.c-
/// Standard 1000 Hz (s. `Fc::scheduler`).
const ACC_US: u32 = 1_000;
/// Boot-Wartezeit wie in `tests/motor_off.rs` (Arming-Grace 5 s).
const BOOT_US: u32 = 6_000_000;

/// Ereignisprotokoll der simulierten Hardware. `Env` ist jeder
/// `millis()`-Aufruf: `Fc` baut genau eine Umgebung je `millis()`-Aufruf,
/// und da sich die Uhr zwischen dem `micros()`-Lesen des Schedulers und dem
/// `millis()`-Aufruf nicht weiterstellt (nur `cycles()` stellt vor), ist
/// `now_us` genau das `now_us` der Umgebung.
#[derive(Clone, Debug)]
enum Ev {
    /// `sample()`-Aufruf mit beobachteter Zeit und Ergebnis.
    Sample {
        now_us: u32,
        outcome: Option<Sample>,
    },
    /// Geliefertes Empfängerbyte mit Ankunftszeit.
    Rx { at_us: u32, byte: u8 },
    /// `millis()`-Aufruf = eine Umgebung (`now_us`, `now_ms`).
    Env { now_us: u32, now_ms: u32 },
    /// `motors()`-Aufruf mit beobachteter Zeit und Werten.
    Motors { now_us: u32, values: [f32; 8] },
    /// `order()`-Aufruf (nur die Aufträge, die an die Hardware gehen).
    Order { order: Order },
    /// `serial()`-Aufruf.
    Serial { now_us: u32 },
}

/// Simulierte Uhr wie in `sched_trace.rs`, aber mit zwei unabhängigen
/// Überläufen wie auf echter Hardware: `cycles()` wrappt bei 2^32 Takten
/// (C: `getCycleCounter`), `micros()` bei 2^32 µs (C: `micros()`). Der
/// interne Zähler ist die Summe in Takten (u64); `micros()` ist
/// `summe/168`, nicht `cycles/168` — sonst würde `micros()` schon beim
/// Takt-Überlauf (25,6 s) um 25,6 s zurückspringen, was die modulare
/// µs-Arithmetik (cmpTimeUs) nicht verkraftet.
struct SimClock {
    cycles: Rc<Cell<u64>>,
}

impl Clock for SimClock {
    fn micros(&self) -> u32 {
        (self.cycles.get() / u64::from(CYCLES_PER_US)) as u32
    }
    fn millis(&self) -> u32 {
        self.micros() / 1000
    }
    fn cycles(&self) -> u32 {
        self.cycles.set(self.cycles.get() + 17);
        self.cycles.get() as u32
    }
    fn cycles_per_us(&self) -> u32 {
        CYCLES_PER_US
    }
}

type SharedChip = Rc<RefCell<SimSpi<OsdChip>>>;

/// Bus zum simulierten OSD-Baustein. Jede Übertragung kostet Zeit wie bei 10 MHz und blockiert die Hauptschleife.
struct OsdBus {
    chip: SharedChip,
    cycles: Rc<Cell<u64>>,
}

impl OsdBus {
    fn on<R>(&mut self, f: impl FnOnce(&mut SimSpi<OsdChip>) -> R) -> R {
        let chip = &mut *self.chip.borrow_mut();
        chip.now_us = self.cycles.get() / u64::from(CYCLES_PER_US);
        chip.log.clear();
        f(chip)
    }
    fn spend_ns(&mut self, ns: u64) {
        self.cycles
            .set(self.cycles.get() + ns * u64::from(CYCLES_PER_US) / 1000);
    }
}

impl SpiDevice for OsdBus {
    fn set_max_clock(&mut self, _hz: u32) {}
    fn transfer(&mut self, tx: &[&[u8]], rx: &mut [u8]) {
        let bytes = tx.iter().map(|part| part.len()).sum::<usize>() + rx.len();
        self.on(|chip| chip.transfer(tx, rx));
        self.spend_ns(1000 + 800 * bytes as u64);
    }
    fn start_write(&mut self, tx: &[&[u8]]) {
        self.transfer(tx, &mut []);
    }
    fn busy(&mut self) -> bool {
        false
    }
    fn wait(&mut self) {}
    fn has_dma(&self) -> bool {
        false
    }
    fn delay_us(&mut self, us: u32) {
        self.spend_ns(u64::from(us) * 1000);
    }
    fn now_ms(&mut self) -> u32 {
        self.now_us() / 1000
    }
    fn now_us(&mut self) -> u32 {
        (self.cycles.get() / u64::from(CYCLES_PER_US)) as u32
    }
}

/// Videosender mit SmartAudio 2.0 oder Tramp an seinem UART. Im Eindrahtbetrieb hört die Firmware bei
/// SmartAudio ihre eigenen Rahmen mit.
struct SimVtx {
    rx: VecDeque<u8>,
    baud: u32,
    /// Empfangene Rahmen der Firmware
    sent: Vec<Vec<u8>>,
    /// SmartAudio: Kanal 0..39, Leistungsstufe, Betriebsart
    channel: u8,
    power: u8,
    mode: u8,
    freq: u16,
    /// Tramp
    mw: u16,
    pit: u8,
}

/// SmartAudio-Prüfsumme, Polynom 0xD5
fn crc8_sa(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |crc, &b| {
        (0..8).fold(
            crc ^ b,
            |c, _| if c & 0x80 != 0 { c << 1 ^ 0xD5 } else { c << 1 },
        )
    })
}

impl SimVtx {
    fn new(baud: u32) -> Self {
        Self {
            rx: VecDeque::new(),
            baud,
            sent: Vec::new(),
            channel: 0,
            power: 0,
            mode: 0,
            freq: 5865,
            mw: 25,
            pit: 0,
        }
    }

    fn answer(&mut self, body: &[u8]) {
        self.rx.extend([0xAA, 0x55]);
        self.rx.extend(body);
        self.rx.push_back(crc8_sa(body));
    }

    fn smart_audio(&mut self, frame: &[u8]) {
        assert_eq!(
            crc8_sa(&frame[..frame.len() - 1]),
            frame[frame.len() - 1],
            "{frame:02x?}"
        );
        // Echo der eigenen Bytes
        self.rx.extend(frame);
        match frame[2] >> 1 {
            1 => {
                let [hi, lo] = self.freq.to_be_bytes();
                self.answer(&[0x09, 5, self.channel, self.power, self.mode, hi, lo]);
            }
            2 => {
                self.power = frame[4];
                self.answer(&[0x02, 2, self.power, 1]);
            }
            3 => {
                self.channel = frame[4];
                self.mode &= !1;
                self.answer(&[0x03, 2, self.channel, 1]);
            }
            4 => {
                let value = u16::from_be_bytes([frame[4], frame[5]]);
                if value & 0x4000 != 0 {
                    let [hi, lo] = (0x4000 | 5584u16).to_be_bytes();
                    self.answer(&[0x04, 3, hi, lo, 1]);
                } else {
                    (self.freq, self.mode) = (value, self.mode | 1);
                    self.answer(&[0x04, 3, frame[4], frame[5], 1]);
                }
            }
            cmd => panic!("Befehl {cmd}"),
        }
    }

    fn tramp(&mut self, frame: &[u8]) {
        let value = u16::from_le_bytes([frame[2], frame[3]]);
        let mut reply = [0u8; 16];
        (reply[0], reply[1]) = (0x0F, frame[1]);
        match frame[1] {
            b'r' => reply[2..8].copy_from_slice(&[0x88, 0x13, 0x6F, 0x17, 0x58, 0x02]),
            b'v' => {
                reply[2..4].copy_from_slice(&self.freq.to_le_bytes());
                reply[4..6].copy_from_slice(&self.mw.to_le_bytes());
                reply[7] = self.pit;
                reply[8..10].copy_from_slice(&self.mw.to_le_bytes());
            }
            b's' => reply[6] = 30,
            b'F' => return self.freq = value,
            b'P' => return self.mw = value,
            // `I 0` schaltet den Pit-Modus ein
            b'I' => return self.pit = u8::from(value == 0),
            _ => return,
        }
        reply[14] = reply[1..14]
            .iter()
            .fold(0, |sum: u8, &b| sum.wrapping_add(b));
        self.rx.extend(reply);
    }
}

impl Serial for SimVtx {
    fn read(&mut self) -> Option<u8> {
        self.rx.pop_front()
    }
    fn available(&self) -> usize {
        self.rx.len()
    }
    fn write(&mut self, data: &[u8]) -> usize {
        self.write_all(data);
        data.len()
    }
    fn write_all(&mut self, data: &[u8]) {
        // Die SmartAudio-Leitung ruht auf 0: Das erste Byte geht wie an echter Hardware verloren.
        let data = if data[0] == 0x0F { data } else { &data[1..] };
        self.sent.push(data.to_vec());
        match data[0] {
            0xAA => self.smart_audio(data),
            0x0F => self.tramp(data),
            byte => panic!("Anfang {byte:#x}"),
        }
    }
    fn tx_free(&self) -> usize {
        1024
    }
    fn is_drained(&self) -> bool {
        true
    }
    fn is_connected(&self) -> bool {
        true
    }
    fn set_baud(&mut self, baud: u32) {
        self.baud = baud;
    }
}

/// Simulierte Hardware: Gyro mit wählbarer Rate, ACC mit 1 kHz, CRSF-
/// Empfänger mit 250 Hz, protokollierende Ausgänge.
struct SimHw {
    cycles: Rc<Cell<u64>>,
    log: RefCell<Vec<Ev>>,
    gyro_period_us: u32,
    acc_period_us: u32,
    gyro_ok: bool,
    gyro_raw: [i16; 3],
    acc_raw: [i16; 3],
    /// Drehraten über die Lieferungen variieren (langsam, klein).
    wave: bool,
    deliveries: u32,
    last_sample_us: u32,
    last_acc_us: u32,
    link_up: bool,
    /// Kanäle über `MSP_SET_RAW_RC` statt CRSF
    msp: bool,
    channels: [u16; 16],
    next_frame_us: u32,
    rx_queue: VecDeque<(u8, u32)>,
    serial_cost_us: u32,
    last_motors: [f32; 8],
    osd: Option<OsdScreen<OsdBus>>,
    /// Uhr für [`FcHw::screen`]
    micros: Box<dyn Fn() -> u32>,
    /// Gesendete Telemetrie-Rahmen mit Zeit
    telemetry: Vec<(u32, Vec<u8>)>,
    /// Zusätzliche Bytes vom Empfänger
    extra_rx: Vec<u8>,
    /// Zeit und Zustand bei jeder Änderung des Summers
    beeps: Vec<(u32, bool)>,
    pinio: [Option<bool>; 4],
    configurator: bool,
    analog: Analog,
    app_config: Config,
    change: Option<ConfigChange>,
    calibrate: bool,
    calibrated: Vec<([i16; 3], [i16; 2])>,
    /// Sperren von App und Befehlszeile
    locks: ArmingLocks,
    /// Gemeldete Änderungen des Piloten
    pilot: Vec<PilotChange>,
    /// Drehzahlen der Motorregler
    speeds: Option<MotorSpeeds>,
    /// Schwingung auf der ersten Sensorachse in Hz, aus den Lieferungen gerechnet
    vibration_hz: f32,
    /// Videosender an seinem UART, nur wenn die Einstellungen einen nennen
    vtx: Option<SimVtx>,
    vtx_report: Option<Report>,
    vtx_request: Option<VtxRequest>,
}

impl SimHw {
    fn new(cycles: Rc<Cell<u64>>, gyro_period_us: u32, start_us: u32) -> Self {
        let clock = cycles.clone();
        let micros = Box::new(move || (clock.get() / u64::from(CYCLES_PER_US)) as u32);
        Self {
            cycles,
            log: RefCell::new(Vec::new()),
            gyro_period_us,
            acc_period_us: ACC_US,
            gyro_ok: true,
            gyro_raw: [0; 3],
            acc_raw: [0, 0, 2048],
            wave: false,
            deliveries: 0,
            // Erste Lieferung sofort.
            last_sample_us: start_us.wrapping_sub(gyro_period_us),
            last_acc_us: start_us.wrapping_sub(ACC_US),
            link_up: true,
            msp: false,
            channels: IDLE,
            next_frame_us: start_us,
            rx_queue: VecDeque::new(),
            serial_cost_us: 0,
            last_motors: [0.0; 8],
            osd: None,
            micros,
            telemetry: Vec::new(),
            extra_rx: Vec::new(),
            beeps: Vec::new(),
            pinio: [None; 4],
            configurator: false,
            analog: Analog::default(),
            app_config: test_config(),
            change: None,
            calibrate: false,
            calibrated: Vec::new(),
            locks: ArmingLocks::default(),
            pilot: Vec::new(),
            speeds: None,
            vibration_hz: 0.0,
            vtx: None,
            vtx_report: None,
            vtx_request: None,
        }
    }

    fn micros(&self) -> u32 {
        (self.cycles.get() / u64::from(CYCLES_PER_US)) as u32
    }

    fn advance(&self, us: u32) {
        self.cycles
            .set(self.cycles.get() + u64::from(us) * u64::from(CYCLES_PER_US));
    }
}

impl FcHw for SimHw {
    fn sample(&mut self) -> Option<Sample> {
        let now = self.micros();
        let outcome = if !self.gyro_ok {
            None
        } else if now.wrapping_sub(self.last_sample_us) >= self.gyro_period_us {
            self.last_sample_us = now;
            self.deliveries = self.deliveries.wrapping_add(1);
            if self.wave {
                // Langsam wechselnde, kleine Drehraten (roh, ca. ±10 °/s),
                // damit keine Schutzfunktion (Runaway, Crash, Spin) auslöst.
                let n = (self.deliveries / 160) as i16;
                self.gyro_raw = [(n % 21) * 16 - 160, (n % 16) * 16 - 120, (n % 11) * 16 - 80];
            }
            if self.vibration_hz > 0.0 {
                let t = f64::from(self.deliveries % 8000) * f64::from(self.gyro_period_us) * 1e-6;
                let angle = t * f64::from(self.vibration_hz) * std::f64::consts::TAU;
                self.gyro_raw = [(angle.sin() * 1000.0) as i16, 0, 0];
            }
            let acc = if now.wrapping_sub(self.last_acc_us) >= self.acc_period_us {
                self.last_acc_us = now;
                Some(self.acc_raw)
            } else {
                None
            };
            Some(Sample {
                gyro: self.gyro_raw,
                acc,
            })
        } else {
            None
        };
        self.log.borrow_mut().push(Ev::Sample {
            now_us: now,
            outcome,
        });
        outcome
    }

    fn gyro_sync(&self) -> GyroSync {
        GyroSync {
            has_exti: false,
            detected_exti: 0,
            sync_exti_cycles: 0,
            short_period: false,
        }
    }

    fn rx_byte(&mut self) -> Option<(u8, u32)> {
        let now = self.micros();
        while self.link_up && !self.msp && now.wrapping_sub(self.next_frame_us) as i32 >= 0 {
            let at = self.next_frame_us;
            self.next_frame_us = self.next_frame_us.wrapping_add(FRAME_US);
            for b in crsf_rc_frame(&self.channels) {
                self.rx_queue.push_back((b, at));
            }
        }
        if self.rx_queue.is_empty() {
            for b in std::mem::take(&mut self.extra_rx) {
                self.rx_queue.push_back((b, now));
            }
        }
        let (b, at) = self.rx_queue.pop_front()?;
        self.log.borrow_mut().push(Ev::Rx { at_us: at, byte: b });
        Some((b, at))
    }

    fn motors(&mut self, values: &[f32; 8]) {
        self.last_motors = *values;
        self.log.borrow_mut().push(Ev::Motors {
            now_us: self.micros(),
            values: *values,
        });
    }

    fn motor_speeds(&mut self) -> Option<MotorSpeeds> {
        self.speeds
    }

    fn screen(&mut self) -> Option<Screen<'_>> {
        let osd = self.osd.as_mut()?;
        Some((osd, &*self.micros))
    }

    fn vtx_port(&mut self) -> Option<&mut dyn Serial> {
        self.vtx.as_mut().map(|vtx| vtx as &mut dyn Serial)
    }

    fn vtx_changed(&mut self, settings: &VtxSettingsConfig, _save: bool) {
        *self.app_config.get_mut::<VtxSettingsConfig>() = *settings;
    }

    fn vtx_report(&mut self, report: &Report) {
        self.vtx_report = Some(*report);
    }

    fn vtx_request(&mut self) -> Option<(VtxRequest, &Config)> {
        Some((self.vtx_request.take()?, &self.app_config))
    }

    fn osd_task(&mut self, cfg: &Config) -> Option<&'static mut OsdTask> {
        Some(Box::leak(Box::new(OsdTask::new(cfg))))
    }

    fn core_temperature(&self) -> i16 {
        40
    }

    fn send_telemetry(&mut self, data: &[u8]) {
        let now_us = self.micros();
        self.telemetry.push((now_us, data.to_vec()));
    }

    fn order(&mut self, order: &Order) {
        self.log.borrow_mut().push(Ev::Order {
            order: order.clone(),
        });
    }

    fn acc_calibration(&mut self) -> bool {
        std::mem::take(&mut self.calibrate)
    }

    fn acc_calibrated(&mut self, zero: [i16; 3], trims: [i16; 2]) {
        self.calibrated.push((zero, trims));
    }

    fn pilot_changed(&mut self, change: &PilotChange, cfg: &Config) {
        change.copy(cfg, &mut self.app_config);
        self.pilot.push(*change);
    }

    fn arming_locks(&self) -> ArmingLocks {
        self.locks
    }

    fn msp_channels(&mut self) -> Option<[u16; 18]> {
        let now = self.micros();
        if !self.msp || !self.link_up || (now.wrapping_sub(self.next_frame_us) as i32) < 0 {
            return None;
        }
        self.next_frame_us = now.wrapping_add(FRAME_US);
        let mut out = [0; 18];
        out[..16].copy_from_slice(&self.channels);
        Some(out)
    }

    fn config_change(&mut self) -> Option<(ConfigChange, &Config)> {
        Some((self.change.take()?, &self.app_config))
    }

    fn analog(&self) -> Analog {
        self.analog
    }

    fn configurator_active(&self) -> bool {
        self.configurator
    }

    fn beep(&mut self, on: bool) {
        self.beeps.push((self.micros(), on));
    }

    fn pinio(&mut self, index: usize, on: bool) {
        self.pinio[index] = Some(on);
    }

    fn serial(&mut self, _view: &FlightView) {
        if self.serial_cost_us != 0 {
            self.advance(self.serial_cost_us);
        }
        // Zeit nach der Buchung: Der USB-Schritt belegt die Zeit, das
        // Fenster „danach laufen Gyro-Takte" beginnt erst hinter ihm.
        self.log.borrow_mut().push(Ev::Serial {
            now_us: self.micros(),
        });
    }

    fn micros(&self) -> u32 {
        self.micros()
    }

    fn millis(&self) -> u32 {
        let now_us = self.micros();
        let now_ms = now_us / 1000;
        self.log.borrow_mut().push(Ev::Env { now_us, now_ms });
        now_ms
    }

    fn dshot_ready(&mut self) -> bool {
        true
    }
}

/// Bytes einer Parametergruppe, wie `bf-fw-stm32` sie liest.
fn group(cfg: &Config, pgn: u16) -> Option<&[u8]> {
    let idx = find(pgn)?;
    if cfg.state(idx) == PgState::Unported {
        return None;
    }
    Some(cfg.bytes(idx))
}

/// Gyro und Beschleunigung aus der Konfiguration wie in `bf-fw-stm32`
/// (`sensors.rs`): Gruppen 2, 10, 35, 540, 544, 554.
fn make_sensors(
    cfg: &Config,
    sample_us: u32,
    denom: u8,
) -> (Gyro, Acceleration, AccelerometerConfig) {
    let board_degrees = board_alignment_degrees(group(cfg, 2).expect("boardAlignment"))
        .expect("boardAlignment zu kurz");
    let gyro_cfg = GyroConfig::from_bytes(group(cfg, 10).expect("gyroConfig")).expect("gyroConfig");
    let acc_cfg = AccelerometerConfig::from_bytes(group(cfg, 35).expect("accelerometerConfig"))
        .expect("accelerometerConfig");
    let dev = GyroDeviceConfig::from_bytes(group(cfg, 540).expect("gyroDeviceConfig"))
        .expect("gyroDeviceConfig");
    let rpm_cfg = RpmFilterConfig::from_bytes(group(cfg, 544).expect("rpmFilterConfig"))
        .expect("rpmFilterConfig");
    let dyn_cfg = DynNotchConfig::from_bytes(group(cfg, 554).expect("dynNotchConfig"))
        .expect("dynNotchConfig");
    let orientation = SensorOrientation {
        align: SensorAlign::from_u8(dev.alignment),
        custom: matrix_from_decidegrees(dev.custom_alignment),
        board: BoardAlignment::new(board_degrees),
    };
    let gyro = Gyro::new(&GyroSetup {
        config: gyro_cfg,
        dyn_notch: dyn_cfg,
        rpm: rpm_cfg,
        orientation,
        scale: 2000.0 / 32768.0,
        has_overflow_protection: true,
        sample_looptime_us: sample_us,
        target_looptime_us: sample_us * u32::from(denom),
        max_yaw_rate: 1998,
    });
    let acc = Acceleration::new(&acc_cfg, orientation, 2048, 1000);
    (gyro, acc, acc_cfg)
}

/// Ein Scheduler-Schritt mit den Tasks, die darin liefen.
struct StepRec {
    ran: [bool; TASKS],
    log_start: usize,
}

/// Prüfstand: `Fc` im Scheduler an simulierter Uhr und Hardware.
struct Rig {
    fc: Fc<SimHw>,
    sched: Scheduler<Fc<SimHw>, TASKS>,
    clk: SimClock,
    start_us: u32,
    sample_us: u32,
    denom: u8,
    steps: Vec<StepRec>,
}

impl Rig {
    fn new(sample_us: u32, denom: u8) -> Self {
        Self::with_start(sample_us, denom, 0)
    }

    fn with_start(sample_us: u32, denom: u8, start_us: u32) -> Self {
        Self::with_config(test_config(), sample_us, denom, start_us)
    }

    fn with_config(cfg: Config, sample_us: u32, denom: u8, start_us: u32) -> Self {
        Self::with_osd(cfg, sample_us, denom, start_us, None)
    }

    fn with_osd(
        cfg: Config,
        sample_us: u32,
        denom: u8,
        start_us: u32,
        chip: Option<&SharedChip>,
    ) -> Self {
        let (gyro, acc, acc_cfg) = make_sensors(&cfg, sample_us, denom);
        // Interner Taktzähler ab `start_us` (µs); `cycles()` und `micros()`
        // wrappen davon unabhängig wie auf echter Hardware.
        let cycles = Rc::new(Cell::new(u64::from(start_us) * u64::from(CYCLES_PER_US)));
        let clk = SimClock {
            cycles: cycles.clone(),
        };
        let osd = chip.and_then(|chip| {
            let bus = OsdBus {
                chip: chip.clone(),
                cycles: cycles.clone(),
            };
            OsdScreen::detect(bus, &cfg)
        });
        let mut hw = SimHw::new(cycles, sample_us, start_us);
        hw.osd = osd;
        hw.vtx = port_settings(&cfg, None).map(|settings| SimVtx::new(settings.baud));
        let fc = Fc::new(
            cfg,
            gyro,
            acc,
            acc_cfg,
            denom,
            sample_us * u32::from(denom),
            hw,
        );
        let mut sched = Fc::<SimHw>::scheduler(sample_us as i32);
        sched.init(&clk);
        // Freigabe wie tasksInit (tasks.c:568): SERIAL, GYRO, FILTER, PID,
        // ACC, ATTITUDE, RX; SYSTEM trägt init selbst. Die Akku-Tasks schaltet `battery_rig` zu.
        for task in [
            id::SERIAL,
            id::GYRO,
            id::FILTER,
            id::PID,
            id::ACC,
            id::ATTITUDE,
            id::RX,
        ] {
            sched.set_enabled(task, true);
        }
        sched.set_enabled(id::VTXCTRL, fc.vtx_used());
        sched.enable_gyro();
        Self {
            fc,
            sched,
            clk,
            start_us,
            sample_us,
            denom,
            steps: Vec::new(),
        }
    }

    fn now_us(&self) -> u32 {
        self.clk.micros()
    }

    fn run_counts(&self) -> [u32; TASKS] {
        let mut counts = [0; TASKS];
        for (i, slot) in counts.iter_mut().enumerate() {
            *slot = self.sched.task(i).map_or(0, |t| t.run_count);
        }
        counts
    }

    /// Ein Scheduler-Schritt mit `apply` danach; wird für die Wiedergabe
    /// protokolliert, wenn etwas lief oder das Protokoll wuchs.
    fn step(&mut self) {
        let log_start = self.fc.hw.log.borrow().len();
        let before = self.run_counts();
        self.sched.step(&mut self.fc, &self.clk);
        self.fc.apply(&mut self.sched, &self.clk);
        let after = self.run_counts();
        let mut ran = [false; TASKS];
        for i in 0..TASKS {
            ran[i] = after[i] != before[i];
        }
        if ran.iter().any(|&r| r) || self.fc.hw.log.borrow().len() != log_start {
            self.steps.push(StepRec { ran, log_start });
        }
    }

    fn run_for(&mut self, us: u32) {
        let end = self.now_us().wrapping_add(us);
        while (self.now_us().wrapping_sub(end) as i32) < 0 {
            self.step();
        }
    }

    fn run_until(&mut self, target_us: u32) {
        while (self.now_us().wrapping_sub(target_us) as i32) < 0 {
            self.step();
        }
    }

    /// Boot abwarten, über AUX1 scharf schalten, schweben. Liefert die
    /// Schwebe-Kanäle.
    fn hover(&mut self, throttle_us: u16) -> [u16; 16] {
        let rest = self.fc.flight.mixer.rt.ends.disarm;
        self.run_for(BOOT_US);
        let mut arm_ch = IDLE;
        arm_ch[4] = 2000;
        self.fc.hw.channels = arm_ch;
        self.run_for(300_000);
        assert!(self.fc.flight.sh.armed(), "nicht scharfgeschaltet");
        let mut hov = arm_ch;
        hov[2] = throttle_us;
        self.fc.hw.channels = hov;
        self.run_for(500_000);
        assert!(
            self.fc.hw.last_motors[0] > rest,
            "Schweben nicht erreicht: {:?}",
            self.fc.hw.last_motors
        );
        hov
    }
}

/// Umgebung der Wiedergabe: wie `Fc::env` mit den Konstanten der
/// simulierten Hardware (`dshot_ready` true, kein Konfigurator).
fn replay_env(now_us: u32, now_ms: u32, gyro: &Gyro, acc: &Acceleration) -> Env {
    Env {
        now_us,
        now_ms,
        rssi_adc: None,
        gyro_calibrating: !gyro.is_calibrated(),
        acc_calibrating: !acc.is_calibrated_now(),
        dshot_ready: true,
        configurator: false,
    }
}

/// Nächstes Ereignis der Wiedergabe.
fn next_ev<'a>(slice: &'a [Ev], cur: &mut usize) -> &'a Ev {
    let ev = slice
        .get(*cur)
        .unwrap_or_else(|| panic!("Protokoll zu kurz"));
    *cur += 1;
    ev
}

/// Erwartet ein `Env`-Ereignis und liefert (`now_us`, `now_ms`).
fn take_env(slice: &[Ev], cur: &mut usize) -> (u32, u32) {
    match next_ev(slice, cur) {
        Ev::Env { now_us, now_ms } => (*now_us, *now_ms),
        other => panic!("erwartete Env, bekam {other:?}"),
    }
}

/// Wiedergabe desselben Ablaufs direkt über `Flight`: eigene Sensoren,
/// gleiche äußere Eingänge aus dem Protokoll, bitgleiche Motorwerte.
struct Replay {
    cfg: Config,
    flight: Flight,
    gyro: Gyro,
    acc: Acceleration,
    acc_cfg: AccelerometerConfig,
    acc_pending: Option<[i16; 3]>,
    last_raw: [i16; 3],
    t_realtime: u32,
}

impl Replay {
    fn new(cfg: &Config, start_us: u32, sample_us: u32, denom: u8) -> Self {
        let (gyro, acc, acc_cfg) = make_sensors(cfg, sample_us, denom);
        let flight = Flight::new(
            cfg,
            start_us,
            sample_us * u32::from(denom),
            sensor::GYRO | sensor::ACC,
        );
        Self {
            cfg: test_config(),
            flight,
            gyro,
            acc,
            acc_cfg,
            acc_pending: None,
            last_raw: [0; 3],
            t_realtime: 0,
        }
    }

    /// Aufträge wie `Fc::route_order`: `AttitudeRate` betrifft nur den
    /// Scheduler, `GyroDynLpf`/Kalibrierung gehen an den eigenen Gyro, alles
    /// Übrige muss mit dem Protokoll übereinstimmen.
    fn emit<'a>(gyro: &'a mut Gyro, slice: &'a [Ev], cur: &'a mut usize) -> impl FnMut(Order) + 'a {
        move |order: Order| match order {
            Order::AttitudeRate { .. } => {}
            Order::GyroDynLpf(throttle) => gyro.update_dyn_lpf(throttle),
            Order::GyroCalibration { first_arm } => gyro.start_calibration(first_arm),
            other => match next_ev(slice, cur) {
                Ev::Order {
                    order: expected, ..
                } => {
                    assert_eq!(expected, &other, "Auftrag weicht ab")
                }
                ev => panic!("erwartete Order, bekam {ev:?}"),
            },
        }
    }
}

/// Spielt den protokollierten Ablauf durch `Flight` nach und vergleicht
/// jeden Reglertakt bitgenau.
fn replay(rig: &Rig) {
    let cfg = test_config();
    let mut r = Replay::new(&cfg, rig.start_us, rig.sample_us, rig.denom);
    let log = rig.fc.hw.log.borrow();
    let rx_cfg = r.cfg.get::<RxConfig>();
    let f3d_cfg = r.cfg.get::<Flight3DConfig>();
    let mut pid_ticks = 0u32;
    for (i, rec) in rig.steps.iter().enumerate() {
        let end = rig
            .steps
            .get(i + 1)
            .map_or(log.len(), |next| next.log_start);
        let slice = &log[rec.log_start..end];
        let mut cur = 0usize;
        if rec.ran[id::GYRO] {
            let (t, outcome) = match next_ev(slice, &mut cur) {
                Ev::Sample { now_us, outcome } => (*now_us, *outcome),
                other => panic!("erwartete Sample, bekam {other:?}"),
            };
            r.t_realtime = t;
            match outcome {
                Some(sample) => {
                    r.last_raw = sample.gyro;
                    let _ = r.gyro.update(sample.gyro);
                    if let Some(acc) = sample.acc {
                        r.acc_pending = Some(acc);
                    }
                }
                None => {
                    let last = r.last_raw;
                    let _ = r.gyro.update(last);
                }
            }
        }
        if rec.ran[id::FILTER] {
            let throttle = throttle_percent(&r.flight.sh, rx_cfg, f3d_cfg).unsigned_abs();
            let motors = MotorRpm {
                telemetry: false,
                hz: &[],
                cycle_time_multiplier: 1.0,
            };
            r.gyro.filter(r.t_realtime, &motors, throttle);
        }
        if rec.ran[id::PID] {
            let (nu, nm) = take_env(slice, &mut cur);
            assert_eq!(nu, r.t_realtime, "Umgebung des Reglertakts");
            let env = replay_env(nu, nm, &r.gyro, &r.acc);
            let gyro_in = r.gyro.filtered;
            let mut emit = Replay::emit(&mut r.gyro, slice, &mut cur);
            let motors = *r.flight.pid_step(&r.cfg, &env, gyro_in, &mut emit);
            drop(emit);
            match next_ev(slice, &mut cur) {
                Ev::Motors { now_us, values } => {
                    assert_eq!(*now_us, nu, "Zeit der Motorwerte");
                    for (axis, (&ist, &soll)) in motors.iter().zip(values.iter()).enumerate() {
                        assert_eq!(
                            ist.to_bits(),
                            soll.to_bits(),
                            "Motor {axis} weicht ab (Takt {pid_ticks})"
                        );
                    }
                }
                other => panic!("erwartete Motors, bekam {other:?}"),
            }
            pid_ticks += 1;
        }
        if rec.ran[id::GYRO] {
            // rx_frame_check: erst die Bytes, dann die Umgebung.
            while matches!(slice.get(cur), Some(Ev::Rx { .. })) {
                if let Ev::Rx { at_us, byte, .. } = next_ev(slice, &mut cur) {
                    r.flight.rx_byte(*at_us, *byte);
                }
            }
            let (nu, nm) = take_env(slice, &mut cur);
            let env = replay_env(nu, nm, &r.gyro, &r.acc);
            r.flight.rx_pending(&r.cfg, &env);
            // Failsafe-Takt: er liegt zwischen rx_frame_check und dem
            // Checker-Task; die Zahl der restlichen Env-Ereignisse abzüglich
            // des Checker-Tasks ergibt ihn (0 oder 1).
            let envs_left = slice[cur..]
                .iter()
                .filter(|ev| matches!(ev, Ev::Env { .. }))
                .count();
            let checker_env = usize::from(rec.ran[id::ATTITUDE] || rec.ran[id::RX]);
            assert!(envs_left >= checker_env, "Umgebungen fehlen im Protokoll");
            if envs_left - checker_env == 1 {
                let (nu, nm) = take_env(slice, &mut cur);
                let env = replay_env(nu, nm, &r.gyro, &r.acc);
                r.flight.failsafe_step(&r.cfg, &env);
            }
        }
        // Prüffunktion des RX-Tasks: Bytes vor dem Checker-Task.
        while matches!(slice.get(cur), Some(Ev::Rx { .. })) {
            if let Ev::Rx { at_us, byte, .. } = next_ev(slice, &mut cur) {
                r.flight.rx_byte(*at_us, *byte);
            }
        }
        if rec.ran[id::ATTITUDE] {
            let (nu, nm) = take_env(slice, &mut cur);
            let env = replay_env(nu, nm, &r.gyro, &r.acc);
            let acc_in = AccInput {
                adc: [r.acc.adc.x, r.acc.adc.y, r.acc.adc.z],
                magnitude: r.acc.magnitude,
                updated_once: r.acc.updated_once,
            };
            let gyro_avg = r.gyro.imu;
            r.flight.attitude_step(&env, gyro_avg, &acc_in);
        } else if rec.ran[id::RX] {
            let (nu, nm) = take_env(slice, &mut cur);
            let env = replay_env(nu, nm, &r.gyro, &r.acc);
            let mut emit = Replay::emit(&mut r.gyro, slice, &mut cur);
            r.flight.rx_step(&r.cfg, &env, &mut emit);
            drop(emit);
        } else if rec.ran[id::SERIAL] {
            match next_ev(slice, &mut cur) {
                Ev::Serial { .. } => {}
                other => panic!("erwartete Serial, bekam {other:?}"),
            }
        } else if rec.ran[id::ACC] {
            if let Some(raw) = r.acc_pending.take() {
                let _ = r.acc.update(raw, &mut r.acc_cfg);
            }
        }
        assert_eq!(cur, slice.len(), "unverbrauchte Ereignisse im Schritt {i}");
    }
    assert!(pid_ticks > 0, "kein Reglertakt protokolliert");
}

/// Soll/Ist innerhalb von 2 %.
fn within_2pct(ist: u32, soll: u32) -> bool {
    let diff = ist.abs_diff(soll);
    diff * 100 <= soll * 2
}

#[test]
fn rates() {
    for (sample_us, hz) in [(125u32, 8000u32), (312, 3200)] {
        for denom in [1u8, 2, 4] {
            let mut rig = Rig::new(sample_us, denom);
            rig.run_for(2_000_000);
            let counts = rig.run_counts();
            let gyro_soll = 2_000_000 / sample_us;
            let mut message = format!("{hz} Hz, Teiler {denom}: ");
            for (task, soll) in [
                (id::GYRO, gyro_soll),
                (id::FILTER, gyro_soll / u32::from(denom)),
                (id::PID, gyro_soll / u32::from(denom)),
                (id::ATTITUDE, 200),
                (id::SERIAL, 200),
                // 250 Hz Rahmen, je Rahmen drei Zustände (CHECK, MODES,
                // UPDATE) wie taskUpdateRxMain.
                (id::RX, 3 * (2_000_000 / FRAME_US)),
            ] {
                assert!(
                    within_2pct(counts[task], soll),
                    "{message}Task {task}: {} statt {soll}",
                    counts[task]
                );
                message.push_str(&format!("T{task}={} ", counts[task]));
            }
        }
    }
}

/// Laufzahlen je Task über einen Schritt.
fn deltas(before: &[u32; TASKS], after: &[u32; TASKS]) -> [u32; TASKS] {
    let mut d = [0; TASKS];
    for i in 0..TASKS {
        d[i] = after[i] - before[i];
    }
    d
}

#[test]
fn order_within_cycle() {
    // Teiler 1: Gyro, Filter und Regler im selben Takt.
    let mut rig = Rig::new(125, 1);
    for _ in 0..500 {
        let before = rig.run_counts();
        rig.step();
        let after = rig.run_counts();
        let d = deltas(&before, &after);
        if d[id::GYRO] != 0 {
            assert_eq!(d[id::FILTER], 1, "Filter nicht im selben Takt");
            assert_eq!(d[id::PID], 1, "Regler nicht im selben Takt");
        }
    }
    // Teiler 2 und 4: Filter und Regler an den Stellen wie in C
    // (core.c:1560-1593): Teiler 2 abwechselnd Regler/Filter, Teiler 4 im
    // Vierertakt [-, Regler, -, Filter].
    for (denom, expected) in [
        (2u8, vec![(0u32, 1u32), (1, 0)]),
        (4u8, vec![(0, 0), (0, 1), (0, 0), (1, 0)]),
    ] {
        let mut rig = Rig::new(125, denom);
        let mut pattern = Vec::new();
        while pattern.len() < 4 * expected.len() {
            let before = rig.run_counts();
            rig.step();
            let after = rig.run_counts();
            let d = deltas(&before, &after);
            if d[id::GYRO] != 0 {
                pattern.push((d[id::FILTER], d[id::PID]));
            }
        }
        for (i, got) in pattern.iter().enumerate() {
            assert_eq!(
                *got,
                expected[i % expected.len()],
                "Teiler {denom}: Muster an Stelle {i}"
            );
        }
    }
}

/// Teiler 3 und 8 (von T-1730 gefordert, bisher ungetestet): Muster aus
/// core.c:1560-1593 von Hand nachgerechnet. Teiler 3: Regler beim Zähler 1
/// (3/2 = 1), Filter beim Zähler 3, dazwischen kein Lauf. Teiler 8: Regler
/// beim Zähler 4 (8/2), Filter beim Zähler 8.
#[test]
fn order_within_cycle_dividers_3_and_8() {
    for (denom, expected) in [
        (3u8, vec![(0u32, 1u32), (0, 0), (1, 0)]),
        (
            8u8,
            vec![
                (0, 0),
                (0, 0),
                (0, 0),
                (0, 1),
                (0, 0),
                (0, 0),
                (0, 0),
                (1, 0),
            ],
        ),
    ] {
        let mut rig = Rig::new(125, denom);
        let mut pattern = Vec::new();
        while pattern.len() < 4 * expected.len() {
            let before = rig.run_counts();
            rig.step();
            let after = rig.run_counts();
            let d = deltas(&before, &after);
            if d[id::GYRO] != 0 {
                pattern.push((d[id::FILTER], d[id::PID]));
            }
        }
        for (i, got) in pattern.iter().enumerate() {
            assert_eq!(
                *got,
                expected[i % expected.len()],
                "Teiler {denom}: Muster an Stelle {i}"
            );
        }
    }
}

#[test]
fn arm_fly_disarm() {
    let mut rig = Rig::new(125, 1);
    rig.fc.hw.wave = true;
    let rest = rig.fc.flight.mixer.rt.ends.disarm;
    let hov = rig.hover(1600);
    // 2 s Gas mit Drehraten.
    rig.run_for(2_000_000);
    assert!(rig.fc.flight.sh.armed(), "während des Flugs entschärft");
    assert!(
        rig.fc.hw.last_motors[0] > rest,
        "Motoren nicht über dem Ruhewert: {:?}",
        rig.fc.hw.last_motors
    );
    // Entschärfen über AUX1.
    let mut aus = hov;
    aus[4] = 1000;
    rig.fc.hw.channels = aus;
    rig.run_for(300_000);
    assert!(!rig.fc.flight.sh.armed(), "nicht entschärft");
    assert_eq!(
        rig.fc.hw.last_motors, [rest; 8],
        "Motoren nicht im Ruhewert: {:?}",
        rig.fc.hw.last_motors
    );
    // Derselbe Ablauf direkt über Flight: bitgleiche Motorwerte.
    replay(&rig);
}

#[test]
fn gyro_loss_stops_motors() {
    // Zweiter Start 6,9 s vor dem Überlauf der µs-Uhr (2^32 µs): Das
    // Schweben (6,8 s) endet knapp davor, der Gyro-Ausfall und seine
    // Erkennung überspannen den Überlauf. `with_start` nimmt die Start-µs;
    // Takt- und µs-Uhr wrappen davon unabhängig wie auf echter Hardware.
    for start_us in [0u32, u32::MAX - 6_900_000] {
        let mut rig = Rig::with_start(125, 1, start_us);
        let rest = rig.fc.flight.mixer.rt.ends.disarm;
        rig.hover(1600);
        // Ausfall ab jetzt; die letzte Lieferung steht in der Hardware.
        rig.fc.hw.gyro_ok = false;
        let last = rig.fc.hw.last_sample_us;
        // 99 ms ohne Werte: noch scharf.
        rig.run_until(last.wrapping_add(99_000));
        assert!(
            rig.fc.flight.sh.armed(),
            "nach 99 ms schon entschärft (Start {start_us})"
        );
        assert!(
            rig.fc.hw.last_motors[0] > rest,
            "nach 99 ms schon im Ruhewert (Start {start_us})"
        );
        // Nach 101 ms: Ruhewert und gesperrt.
        rig.run_until(last.wrapping_add(101_000));
        assert!(
            !rig.fc.flight.sh.armed(),
            "nach 101 ms noch scharf (Start {start_us})"
        );
        assert_eq!(
            rig.fc.hw.last_motors, [rest; 8],
            "nach 101 ms nicht im Ruhewert (Start {start_us})"
        );
        assert!(
            rig.fc.flight.sh.arming_disabled & disable::NO_GYRO != 0,
            "NO_GYRO-Sperre fehlt (Start {start_us})"
        );
        // Schalter aus/ein während des Ausfalls: darf nicht scharf werden.
        // Gas auf Ruhestand (IDLE): Wie in C sperrt hoher Gashebel das
        // Schärfen über ARMING_DISABLED_THROTTLE (core.c:453); der Test
        // prüft die Gyro-Sperre, nicht die Gas-Sperre.
        let aus = IDLE;
        rig.fc.hw.channels = aus;
        rig.run_for(100_000);
        let mut an = aus;
        an[4] = 2000;
        rig.fc.hw.channels = an;
        // 1,5 s statt 200 ms: Liegt der µs-Überlauf im Ausfall (zweiter
        // Start), ist `micros()` danach klein, und die C-getreue
        // DSHOT-Beacon-Sperre in `tryArm` (DSHOT_BEACON_GUARD_DELAY_US
        // 1,2 s bei lastBeaconCommandTime 0, core.c) sperrt das Schärfen
        // wie nach jedem Boot. Erst nach 1,2 s testet der Rest die
        // Gyro-Sperre statt der Beacon-Sperre.
        rig.run_for(1_500_000);
        assert!(
            !rig.fc.flight.sh.armed(),
            "trotz Gyro-Ausfall scharf geworden (Start {start_us})"
        );
        // Werte kommen wieder: Sperre weg, aber der Schalter muss neu
        // betätigt werden.
        rig.fc.hw.gyro_ok = true;
        rig.run_for(50_000);
        assert_eq!(
            rig.fc.flight.sh.arming_disabled & disable::NO_GYRO,
            0,
            "NO_GYRO-Sperre bleibt nach Rückkehr der Werte (Start {start_us})"
        );
        assert!(
            !rig.fc.flight.sh.armed(),
            "ohne neue Schalterbetätigung scharf (Start {start_us})"
        );
        let mut aus2 = an;
        aus2[4] = 1000;
        rig.fc.hw.channels = aus2;
        rig.run_for(200_000);
        rig.fc.hw.channels = an;
        rig.run_for(300_000);
        assert!(
            rig.fc.flight.sh.armed(),
            "nach neuer Schalterbetätigung nicht scharf (Start {start_us})"
        );
    }
}

#[test]
fn rx_loss_disarms() {
    let mut rig = Rig::new(125, 1);
    let rest = rig.fc.flight.mixer.rt.ends.disarm;
    rig.hover(1600);
    // Verbindung verloren: keine Bytes mehr.
    rig.fc.hw.link_up = false;
    let start = rig.now_us();
    let mut disarmed_at = None;
    while rig.now_us().wrapping_sub(start) < 5_000_000 {
        rig.step();
        if !rig.fc.flight.sh.armed() {
            disarmed_at = Some(rig.now_us());
            break;
        }
    }
    let at = disarmed_at.unwrap_or_else(|| panic!("Empfängerverlust entschärft nicht"));
    assert!(at.wrapping_sub(start) < 5_000_000, "Entschärfen zu spät");
    rig.run_for(200_000);
    assert!(!rig.fc.flight.sh.armed(), "wieder scharf nach Verlust");
    assert_eq!(
        rig.fc.hw.last_motors, [rest; 8],
        "Motoren nach Verlust nicht im Ruhewert: {:?}",
        rig.fc.hw.last_motors
    );
}

/// `MSP_SET_RAW_RC` steuert wie ein Funkempfänger: scharf, Gas, und ohne neue Rahmen greift das Failsafe.
#[test]
fn msp_receiver_flies_and_fails_safe() {
    let mut cfg = test_config();
    let features = &mut cfg.get_mut::<FeatureConfig>().enabledFeatures;
    *features = *features & !feature::RX_SERIAL | feature::RX_MSP;
    let mut rig = Rig::with_config(cfg, 125, 1, 0);
    let rest = rig.fc.flight.mixer.rt.ends.disarm;
    rig.fc.hw.msp = true;
    rig.hover(1600);
    rig.fc.hw.link_up = false;
    rig.run_for(1_000_000);
    assert!(
        rig.fc.flight.sh.armed(),
        "schon in der Wartezeit entschärft"
    );
    rig.run_for(4_000_000);
    assert!(!rig.fc.flight.sh.armed(), "Ausfall entschärft nicht");
    assert_eq!(rig.fc.hw.last_motors, [rest; 8]);
}

/// Mit einem Funkempfänger bleiben MSP-Kanäle ohne Wirkung.
#[test]
fn msp_channels_do_not_replace_the_radio() {
    let mut rig = Rig::new(125, 1);
    rig.fc.hw.msp = true;
    rig.fc.hw.channels[4] = 2000;
    rig.run_for(BOOT_US + 500_000);
    assert!(!rig.fc.flight.sh.armed());
}

#[test]
fn attitude_rate_changes() {
    let mut rig = Rig::new(125, 1);
    rig.run_for(BOOT_US);
    // Fenster ohne ANGLE: 100 Hz.
    let before = rig.run_counts()[id::ATTITUDE];
    rig.run_for(500_000);
    let slow = rig.run_counts()[id::ATTITUDE] - before;
    assert!(
        within_2pct(slow, 50),
        "Lage-Task ohne ANGLE: {slow} statt 50"
    );
    // ANGLE an (AUX2 hoch, test_config: BoxANGLE auf AUX2 1700..2100).
    let mut angle = IDLE;
    angle[5] = 2000;
    rig.fc.hw.channels = angle;
    rig.run_for(300_000);
    // C: core.c:1344, Beschleunigungssensor 1 kHz geteilt durch `imu_process_denom` = 2.
    assert_eq!(
        rig.sched.attr(id::ATTITUDE).map(|a| a.period_us),
        Some(2_000)
    );
    let before = rig.run_counts()[id::ATTITUDE];
    rig.run_for(500_000);
    let fast = rig.run_counts()[id::ATTITUDE] - before;
    assert!(
        fast > 3 * slow,
        "Lage-Task ändert die Rate nicht: {fast} statt > {}",
        3 * slow
    );
    // ANGLE aus: zurück auf 100 Hz.
    rig.fc.hw.channels = IDLE;
    rig.run_for(300_000);
    let before = rig.run_counts()[id::ATTITUDE];
    rig.run_for(500_000);
    let back = rig.run_counts()[id::ATTITUDE] - before;
    assert!(
        within_2pct(back, 50),
        "Lage-Task nach ANGLE aus: {back} statt 50"
    );
}

#[test]
fn long_serial_task() {
    let mut rig = Rig::new(125, 1);
    rig.fc.hw.serial_cost_us = 3_000;
    // Zeiten der Gyro-Takte aufzeichnen.
    let mut tick_times = Vec::new();
    let mut last_count = rig.run_counts()[id::GYRO];
    let mut serials = 0u32;
    let start = rig.now_us();
    while rig.now_us().wrapping_sub(start) < 2_000_000 {
        let log_len = rig.fc.hw.log.borrow().len();
        rig.step();
        let count = rig.run_counts()[id::GYRO];
        if count != last_count {
            tick_times.push(rig.now_us());
            last_count = count;
        }
        serials += rig.fc.hw.log.borrow()[log_len..]
            .iter()
            .filter(|ev| matches!(ev, Ev::Serial { .. }))
            .count() as u32;
    }
    // C-verifiziert: Ein Task, dessen Ausführungszeit über der Gyroperiode
    // liegt, passt nie zwischen zwei Gyrotakte. Erst wenn sein Alter
    // TASK_AGE_EXPEDITE_COUNT (1) überschreitet, senkt der Scheduler seine
    // geschätzte Ausführungszeit (Faktor 0,9 je übersprungenem Versuch)
    // unter die Lücke — ein Lauf je 2 Perioden. Der C-Oracle zeigt dasselbe
    // (spec/contracts/golden/scheduler-1.txt, Task E: LOW, 10 ms Periode,
    // 300 µs Kosten > 125 µs Gyroperiode: 12 Läufe statt 25 in 250 ms).
    // Hier: 3 ms bei 10 ms Periode → ein Lauf je ~20 ms → ~100 in 2 s.
    assert!(
        within_2pct(serials, 100),
        "USB-Task nicht C-gemäß gelaufen: {serials} statt ~100"
    );
    assert!(tick_times.len() > 8_000, "Gyrotakt bricht ein");
    // Kein Takt wird nachgeholt: kein Abstand unter 100 µs (Soll 125 µs).
    for pair in tick_times.windows(2) {
        let dt = pair[1].wrapping_sub(pair[0]);
        assert!(dt >= 100, "Gyrotakt nachgeholt: Abstand {dt} µs");
    }
    // Danach läuft der Gyrotakt weiter: nach jedem USB-Schritt folgen
    // Takte (5 ms Fenster, Soll 40 bei 8 kHz).
    let log = rig.fc.hw.log.borrow();
    let mut checked = 0;
    for (i, ev) in log.iter().enumerate() {
        if let Ev::Serial { now_us } = ev {
            let window_end = now_us.wrapping_add(5_000);
            let ticks = tick_times
                .iter()
                .filter(|&&t| {
                    t.wrapping_sub(*now_us) as i32 > 0 && t.wrapping_sub(window_end) as i32 <= 0
                })
                .count();
            assert!(ticks >= 25, "nach USB-Schritt {i} laufen keine Gyro-Takte");
            checked += 1;
            if checked >= 20 {
                break;
            }
        }
    }
    assert!(checked >= 20, "zu wenige USB-Schritte geprüft");
}

#[test]
fn view_matches_flight() {
    let mut rig = Rig::new(125, 1);
    let hov = rig.hover(1600);
    rig.fc.hw.channels = hov;
    rig.run_for(100_000);
    let view = rig.fc.view();
    let cfg = test_config();
    let sh = &rig.fc.flight.sh;
    let rx_cfg = cfg.get::<RxConfig>();
    // Kanäle.
    let channels = rig.fc.flight.receiver.channel_count();
    assert_eq!(view.channels as usize, channels, "Kanalzahl");
    for i in 0..channels {
        let expected = (rc_norm_to_us(sh.rc_data[i]) as i32) as u16;
        assert_eq!(view.rc_us[i], expected, "Kanal {i}");
    }
    // Motoren: motorConvertToExternal wie in C.
    let motor_cfg = cfg.get::<MotorConfig>();
    let f3d = sh.has_feature(feature::F3D);
    for i in 0..8 {
        let v = rig.fc.flight.mixer.motor[i];
        let expected = if is_dshot(motor_cfg.dev_motorProtocol) {
            dshot_to_external(v, f3d)
        } else {
            v as u16
        };
        assert_eq!(view.motors[i], expected, "Motor {i}");
    }
    // Lage, Beschleunigung, Gyro.
    assert_eq!(view.attitude, sh.attitude, "Lage");
    assert_eq!(
        view.acc,
        [rig.fc.acc.adc.x, rig.fc.acc.adc.y, rig.fc.acc.adc.z],
        "Beschleunigung"
    );
    for i in 0..3 {
        assert_eq!(
            view.gyro_dps[i],
            libm::rintf(rig.fc.gyro.filtered[i] / rig.fc.gyro.scale()) as i16,
            "Gyro Achse {i}"
        );
    }
    // Flags und übrige Felder.
    assert_eq!(view.armed, sh.armed(), "Scharf-Flag");
    assert_eq!(view.arming_disable, sh.arming_disabled, "Arming-Sperren");
    assert_eq!(view.flight_modes, sh.flight_mode, "Flugmodi");
    assert_eq!(view.boxes, sh.boxes.0, "Boxen");
    assert_eq!(view.vbat, rig.fc.flight.battery_voltage, "Spannung");
    assert_eq!(view.rssi, rig.fc.flight.link.rssi(rx_cfg), "RSSI");
    assert_eq!(view.cells, 0, "Zellen (Akku nicht im Umfang)");
    assert_eq!(view.amperage, 0, "Strom (nicht im Umfang)");
    assert_eq!(view.mah, 0, "Verbrauch ohne Akku");
    assert_eq!(
        view.battery_state, 4,
        "ohne Akku-Tasks bleibt `BATTERY_INIT`"
    );
    assert!(view.armed, "für den Vergleich scharf");
}

/// Periode je Task, von Hand aus tasks.c:406-430 abgeschrieben.
#[test]
fn task_periods() {
    let sched = Fc::<SimHw>::scheduler(125);
    for (task, name, period_us) in [
        (0, "SYSTEM", 100_000),
        (1, "SERIAL", 10_000),
        (2, "BATTERY_ALERTS", 200_000),
        (3, "GYRO", 125),
        (4, "FILTER", 125),
        (5, "PID", 125),
        (6, "ACC", 1_000),
        (7, "ATTITUDE", 10_000),
        (8, "RX", 30_303),
    ] {
        let attr = sched.attr(task).expect("Task");
        assert_eq!((attr.name, attr.period_us), (name, period_us));
    }
    assert_eq!(
        [id::SYSTEM, id::SERIAL, id::BATTERY_ALERTS, id::ACC, id::RX],
        [0, 1, 2, 6, 8]
    );
}

/// Die Werte für RX und OSD kommen aus `schedulerConfig`; der F411 hat dort 1 statt 25.
#[test]
fn scheduler_settings_from_config() {
    let sched = Rig::new(125, 1).fc.configured_scheduler(125);
    assert_eq!(sched.relax_determinism(), (25, 25));
    assert_eq!(sched.attr(3).map(|a| a.period_us), Some(125));
    let mut cfg = test_config();
    let values = cfg.get_mut::<SchedulerConfig>();
    (values.rxRelaxDeterminism, values.osdRelaxDeterminism) = (1, 300);
    let sched = Rig::with_config(cfg, 125, 1, 0)
        .fc
        .configured_scheduler(125);
    assert_eq!(sched.relax_determinism(), (1, 300));
}

/// Der RX-Task führt je Zustand die längste Dauer mit langsamem Abbau und
/// meldet dem Scheduler die des nächsten Zustands. Für die Rate zählt nur
/// der letzte der drei Schritte (tasks.c:219-279).
#[test]
fn rx_task_sets_its_own_timing() {
    use bf_core::sched::run::SchedHooks;
    let mut rig = Rig::new(125, 1);
    rig.run_for(500_000);
    let sched = Fc::<SimHw>::scheduler(125);
    let attr = sched.attr(id::RX).expect("RX");
    let check = attr.check.expect("Prüfung");
    // Ein Schritt, der `late` µs gedauert hat; `anticipated` kommt vom Scheduler.
    let run = |rig: &mut Rig, late: u32, anticipated: i32| {
        let now = rig.now_us();
        rig.fc.set_anticipated_time(anticipated);
        (attr.run)(&mut rig.fc, now.wrapping_sub(late));
        let timing = rig.fc.take_task_timing();
        assert_eq!(rig.fc.take_task_timing(), Default::default());
        (timing.ignore_exec_rate, timing.next_state_time)
    };
    // Bis der Zustand CHECK ohne wartenden Rahmen erreicht ist.
    while {
        let now = rig.now_us();
        check(&mut rig.fc, now, 0)
    } {
        rig.step();
    }
    // Ohne Rahmen bleibt es bei CHECK. Die Marge ist 1 µs.
    assert_eq!(run(&mut rig, 50, 0), (true, Some(51)));
    // Kürzer: Abbau um 1/64 µs je Schritt.
    assert_eq!(run(&mut rig, 20, 51), (true, Some(50)));
    for _ in 0..63 {
        assert_eq!(run(&mut rig, 20, 50), (true, Some(50)));
    }
    assert_eq!(run(&mut rig, 20, 50), (true, Some(49)));
    // Der Scheduler hat die Erwartung gesenkt; gleich lang zählt als kürzer.
    assert_eq!(run(&mut rig, 29, 30), (true, Some(29)));
    // Ein Rahmen: alle drei Zustände, jeder mit eigener Dauer.
    while !{
        let now = rig.now_us();
        check(&mut rig.fc, now, 0)
    } {
        rig.step();
    }
    let mut frame = |a, b, c| {
        [
            run(&mut rig, a, 0),
            run(&mut rig, b, 0),
            run(&mut rig, c, 0),
        ]
    };
    let first = frame(10, 70, 90);
    assert_eq!(first.map(|s| s.0), [true, true, false]);
    assert_eq!(first[2].1, Some(11), "nach UPDATE folgt CHECK");
    let now = rig.now_us();
    while !{
        let t = rig.now_us();
        check(&mut rig.fc, t, 0)
    } {
        assert!(rig.now_us().wrapping_sub(now) < 100_000, "kein Rahmen");
        rig.step();
    }
    assert_eq!(run(&mut rig, 10, 11).1, Some(71), "nach CHECK folgt MODES");
    // Neu aufgebaute Verstelllisten zählen nicht zur Dauer von MODES (rc_adjustments.c:876)
    rig.fc.flight.adjustments.ranges_changed();
    let now = rig.now_us();
    rig.fc.set_anticipated_time(71);
    (attr.run)(&mut rig.fc, now.wrapping_sub(500));
    let timing = rig.fc.take_task_timing();
    assert!(timing.ignore_exec_time);
    assert_eq!(timing.next_state_time, Some(91), "nach MODES folgt UPDATE");
    run(&mut rig, 10, 91);
    while !{
        let t = rig.now_us();
        check(&mut rig.fc, t, 0)
    } {
        rig.step();
    }
    assert_eq!(run(&mut rig, 10, 11).1, Some(71), "MODES unverändert");
}

/// Box `id` liegt auf AUX2, aktiv über 1700 µs.
fn box_on_aux2(cfg: &mut Config, slot: usize, id: u8) {
    let mac = cfg.get_at_mut::<ModeActivationConditions>(slot);
    mac.modeId = id;
    mac.auxChannelIndex = 1;
    (mac.range_startStep, mac.range_endStep) = (32, 48);
}

/// Mit Summer und Schaltausgängen.
fn signal_rig(change: impl FnOnce(&mut Config)) -> Rig {
    let mut cfg = test_config();
    change(&mut cfg);
    let mut rig = Rig::with_config(cfg, 125, 1, 0);
    rig.sched.set_enabled(id::BEEPER, true);
    rig.sched.set_enabled(id::PINIOBOX, rig.fc.pinio_used());
    rig
}

/// Längen der Töne und Pausen seit `from` in Schritten zu 10 ms, beginnend mit einem Ton.
fn pattern(rig: &Rig, from: usize) -> Vec<u32> {
    let beeps = &rig.fc.hw.beeps[from..];
    if let Some(first) = beeps.first() {
        assert!(first.1, "beginnt mit einer Pause");
    }
    beeps
        .windows(2)
        .map(|w| {
            assert_ne!(w[0].1, w[1].1, "doppelte Meldung");
            (w[1].0.wrapping_sub(w[0].0) + 5_000) / 10_000
        })
        .collect()
}

/// Dieselben Folgen wie `beep_gyroCalibrated`, `beep_armingBeep` und `beep_disarmBeep` (beeper.c:118-150).
#[test]
fn tones_for_calibration_arming_and_disarming() {
    let mut rig = signal_rig(|_| {});
    rig.fc.gyro.start_calibration(false);
    rig.run_for(BOOT_US);
    assert_eq!(pattern(&rig, 0), [20, 10, 20, 10, 20]);

    let from = rig.fc.hw.beeps.len();
    let mut channels = IDLE;
    channels[4] = 2000;
    rig.fc.hw.channels = channels;
    rig.run_for(600_000);
    assert!(rig.fc.flight.sh.armed());
    assert_eq!(pattern(&rig, from), [30, 5, 5]);

    let from = rig.fc.hw.beeps.len();
    rig.fc.hw.channels = IDLE;
    rig.run_for(600_000);
    assert!(!rig.fc.flight.sh.armed());
    assert_eq!(pattern(&rig, from), [15, 5, 15]);
}

/// Der Ton lässt sich mit `beeper -RX_SET` abschalten, ein zweiter Lauf prüft das Muster auf dem Schalter.
#[test]
fn switch_tone_and_its_off_flag() {
    for off in [false, true] {
        let mut rig = signal_rig(|cfg| {
            box_on_aux2(cfg, 5, 15);
            if off {
                cfg.get_mut::<BeeperConfig>().beeper_off_flags |= 1 << 9;
            }
        });
        rig.run_for(BOOT_US);
        let from = rig.fc.hw.beeps.len();
        rig.fc.hw.channels[5] = 2000;
        rig.run_for(1_000_000);
        let heard = pattern(&rig, from);
        if off {
            assert!(heard.is_empty(), "{heard:?}");
            continue;
        }
        assert!(heard.len() >= 7, "{heard:?}");
        assert!(heard.iter().all(|t| (10..=11).contains(t)), "{heard:?}");
        rig.fc.hw.channels[5] = 1000;
        rig.run_for(300_000);
        let count = rig.fc.hw.beeps.len();
        assert!(!rig.fc.hw.beeps[count - 1].1, "Ton bleibt stehen");
        rig.run_for(1_000_000);
        assert_eq!(rig.fc.hw.beeps.len(), count);
    }
}

/// Bei Funkausfall wiederholt sich der Ton, bis der Empfänger wieder da ist.
#[test]
fn lost_link_beeps_until_it_returns() {
    let mut rig = signal_rig(|_| {});
    rig.run_for(BOOT_US);
    rig.fc.hw.link_up = false;
    rig.run_for(2_000_000);
    let from = rig.fc.hw.beeps.len();
    rig.run_for(5_000_000);
    let n = rig.fc.hw.beeps.len() - from;
    assert!((8..=11).contains(&n), "{n} Wechsel in 5 s");
    // Mit verbundener App bleibt es still (failsafe.c:325).
    rig.fc.hw.configurator = true;
    rig.run_for(1_500_000);
    let count = rig.fc.hw.beeps.len();
    rig.run_for(2_000_000);
    assert_eq!(rig.fc.hw.beeps.len(), count);
    rig.fc.hw.configurator = false;
    rig.run_for(1_500_000);
    assert!(rig.fc.hw.beeps.len() > count);
    rig.fc.hw.next_frame_us = rig.now_us();
    rig.fc.hw.link_up = true;
    rig.run_for(3_000_000);
    let count = rig.fc.hw.beeps.len();
    rig.run_for(2_000_000);
    assert_eq!(rig.fc.hw.beeps.len(), count);
    assert!(!rig.fc.hw.beeps[count - 1].1);
}

/// USER1 schaltet Ausgang 1; ARM an Ausgang 2 folgt dem Scharfschalten, nicht dem Schalter.
#[test]
fn switch_outputs_follow_their_box() {
    let mut rig = signal_rig(|cfg| {
        box_on_aux2(cfg, 5, 36);
        cfg.get_mut::<PinioBoxConfig>().permanentId = [40, 0, 255, 255];
    });
    assert!(rig.fc.pinio_used());
    rig.run_for(BOOT_US);
    assert_eq!(rig.fc.hw.pinio, [Some(false), Some(false), None, None]);
    rig.fc.hw.channels[5] = 2000;
    rig.run_for(200_000);
    assert_eq!(rig.fc.hw.pinio, [Some(true), Some(false), None, None]);
    rig.fc.hw.channels[4] = 2000;
    rig.run_for(300_000);
    assert!(rig.fc.flight.sh.armed());
    assert_eq!(rig.fc.hw.pinio, [Some(true), Some(true), None, None]);
    rig.fc.hw.channels = IDLE;
    rig.run_for(300_000);
    assert_eq!(rig.fc.hw.pinio, [Some(false), Some(false), None, None]);

    // Ohne Schalter für eine zugeordnete Box bleibt der Task aus.
    let rig = signal_rig(|cfg| {
        cfg.get_mut::<PinioBoxConfig>().permanentId = [40, 255, 255, 255];
    });
    assert!(!rig.fc.pinio_used());
}

/// Jeder Wechsel eines Flugmodus gibt einen kurzen Ton (runtime_config.c:115 und 129).
#[test]
fn mode_change_is_confirmed() {
    let mut rig = signal_rig(|cfg| box_on_aux2(cfg, 5, 1));
    rig.run_for(BOOT_US);
    for value in [2000, 1000] {
        let from = rig.fc.hw.beeps.len();
        let before = rig.fc.flight.sh.flight_mode;
        rig.fc.hw.channels[5] = value;
        rig.run_for(700_000);
        assert_ne!(rig.fc.flight.sh.flight_mode, before);
        assert_eq!(pattern(&rig, from), [2]);
    }
}

/// Scharf mit stehenden Motoren warnt der Summer alle 2,6 s; Gas geben beendet das sofort, auch mitten im Ton.
#[test]
fn armed_warning_stops_with_throttle() {
    let mut rig = signal_rig(|cfg| {
        let features = cfg.get_mut::<FeatureConfig>();
        features.enabledFeatures =
            (features.enabledFeatures | feature::MOTOR_STOP) & !feature::AIRMODE;
    });
    rig.run_for(BOOT_US);
    rig.fc.hw.channels[4] = 2000;
    rig.run_for(1_000_000);
    assert!(rig.fc.flight.sh.armed());
    let from = rig.fc.hw.beeps.len();
    while rig.fc.hw.beeps.len() == from {
        assert!(rig.now_us() < BOOT_US + 5_000_000, "keine Warnung");
        rig.run_for(10_000);
    }
    rig.fc.hw.channels[2] = 1500;
    rig.run_for(50_000);
    let heard = pattern(&rig, from);
    assert!(heard.len() == 1 && heard[0] < 8, "{heard:?}");
    rig.run_for(4_000_000);
    assert_eq!(rig.fc.hw.beeps.len(), from + 2);
}

/// Rohwert, aus dem mit 3,3 V Referenz und Teiler 11:1 die Spannung in 0,01 V wird.
fn volts(centivolts: u32) -> u16 {
    (centivolts * 4095).div_ceil(3630) as u16
}

fn battery_rig(change: impl FnOnce(&mut Config)) -> Rig {
    let mut rig = signal_rig(|cfg| {
        let bat = cfg.get_mut::<BatteryConfig>();
        (bat.voltageMeterSource, bat.currentMeterSource) = (1, 1);
        change(cfg);
    });
    let tasks = rig.fc.power_tasks();
    assert!(tasks.voltage && tasks.current && tasks.alerts);
    let period_us = (1_000_000 / tasks.voltage_hz) as i32;
    rig.sched.set_enabled(id::BATTERY_VOLTAGE, true);
    rig.sched
        .reschedule(id::BATTERY_VOLTAGE, period_us, &rig.clk);
    rig.sched.set_enabled(id::BATTERY_CURRENT, true);
    rig.sched.set_enabled(id::BATTERY_ALERTS, true);
    rig.fc.hw.analog.vref_mv = 3300;
    rig
}

/// Von USB über einen vollen 4S-Akku bis leer: Zellenzahl, Zustand und Töne (battery.c:185 und 236).
#[test]
fn battery_from_usb_to_empty() {
    let mut rig = battery_rig(|_| {});
    rig.run_for(BOOT_US);
    let view = rig.fc.view();
    assert_eq!((view.cells, view.vbat, view.battery_state), (0, 0, 3));

    rig.fc.hw.analog.battery = volts(1640);
    rig.run_for(25_000_000);
    let view = rig.fc.view();
    assert_eq!((view.cells, view.battery_state), (4, 0));
    assert!(view.vbat.abs_diff(1640) <= 2, "{}", view.vbat);
    assert_eq!(rig.fc.flight.battery_voltage, view.vbat);
    let quiet = rig.fc.hw.beeps.len();
    rig.run_for(2_000_000);
    assert_eq!(rig.fc.hw.beeps.len(), quiet);

    // Warnung unter 3,5 V je Zelle: 250 ms Ton, 500 ms Pause
    rig.fc.hw.analog.battery = volts(1380);
    rig.run_for(25_000_000);
    assert_eq!(rig.fc.view().battery_state, 1);
    let from = rig.fc.hw.beeps.iter().rposition(|b| b.1).unwrap();
    rig.run_for(2_000_000);
    assert!((25..=26).contains(&pattern(&rig, from)[0]));

    // Unter 3,3 V: kritisch, 500 ms Ton
    rig.fc.hw.analog.battery = volts(1300);
    rig.run_for(25_000_000);
    assert_eq!(rig.fc.view().battery_state, 2);
    let from = rig.fc.hw.beeps.iter().rposition(|b| b.1).unwrap();
    rig.run_for(2_000_000);
    assert!((50..=51).contains(&pattern(&rig, from)[0]));

    // Abgesteckt
    rig.fc.hw.analog.battery = 0;
    rig.run_for(25_000_000);
    let view = rig.fc.view();
    assert_eq!((view.cells, view.battery_state), (0, 3));
}

/// Der Strom zählt erst mit erkanntem Akku; eine Stunde Messung wäre zu lang, darum 20 s mit hohem Strom.
#[test]
fn current_is_summed_once_a_battery_is_present() {
    let mut rig = battery_rig(|cfg| {
        cfg.get_mut::<CurrentSensorADCConfig>().scale = 100;
    });
    rig.fc.hw.analog.current = 1241; // 999 mV, bei 100 (0,1 mV/A) rund 99,9 A
    rig.run_for(BOOT_US);
    assert_eq!((rig.fc.view().amperage, rig.fc.view().mah), (0, 0));
    rig.fc.hw.analog.battery = volts(1640);
    rig.run_for(25_000_000);
    let start = rig.fc.view();
    assert_eq!(start.amperage, 9990);
    rig.run_for(20_000_000);
    let used = rig.fc.view().mah - start.mah;
    assert!((550..=560).contains(&used), "{used} mAh in 20 s");
}

/// Die Gasbegrenzung bei leerem Akku erreicht den Regler (rc.c:731).
#[test]
fn empty_battery_limits_throttle() {
    let mut rig = battery_rig(|cfg| cfg.get_mut::<BatteryConfig>().lvcPercentage = 80);
    rig.fc.hw.analog.battery = volts(1640);
    rig.run_for(25_000_000);
    assert_eq!(rig.fc.flight.sh.low_voltage_cutoff, None);
    rig.fc.hw.analog.battery = volts(1300);
    rig.run_for(40_000_000);
    assert_eq!(rig.fc.flight.sh.low_voltage_cutoff, Some(80));
}

/// C: `tasksInit` (tasks.c:582-595) und `voltageMeterGenericInit` (voltage.c:237)
#[test]
fn battery_tasks_follow_the_settings() {
    let tasks = |voltage: u8, current: u8, alerts: u8, sag: u8, rpm_limit: u8| {
        let mut cfg = test_config();
        let bat = cfg.get_mut::<BatteryConfig>();
        (bat.voltageMeterSource, bat.currentMeterSource) = (voltage, current);
        (bat.useVBatAlerts, bat.useConsumptionAlerts) = (alerts, 0);
        cfg.get_at_mut::<PidProfiles>(1).vbat_sag_compensation = sag;
        cfg.get_mut::<MixerConfig>().rpm_limit = rpm_limit;
        cfg.get_mut::<FeatureConfig>().enabledFeatures &= !feature::OSD;
        Rig::with_config(cfg, 125, 1, 0).fc.power_tasks()
    };
    let expect = |voltage, current, alerts, voltage_hz| PowerTasks {
        voltage,
        voltage_hz,
        current,
        alerts,
    };
    assert_eq!(tasks(0, 0, 1, 0, 0), expect(false, false, false, 50));
    assert_eq!(tasks(1, 0, 1, 0, 0), expect(true, false, true, 50));
    assert_eq!(tasks(0, 1, 0, 0, 0), expect(false, true, false, 50));
    assert_eq!(tasks(1, 1, 1, 50, 0), expect(true, true, true, 200));
    assert_eq!(tasks(1, 1, 1, 50, 1), expect(true, true, true, 50));
}

/// Ohne `vbat_alerts` bleibt der Summer still, der Zustand stimmt trotzdem (battery.c:600). Mit Ausgleich des
/// Spannungseinbruchs bekommt der Mischer die Zellenspannung (mixer.c:269).
#[test]
fn silent_battery_and_sag_voltage() {
    let mut rig = battery_rig(|cfg| {
        let bat = cfg.get_mut::<BatteryConfig>();
        (bat.useVBatAlerts, bat.useConsumptionAlerts) = (0, 1);
        cfg.get_at_mut::<PidProfiles>(0).vbat_sag_compensation = 100;
    });
    rig.run_for(BOOT_US);
    rig.fc.hw.analog.battery = volts(1640);
    rig.run_for(10_000_000);
    assert_eq!(rig.fc.view().cells, 4);
    let sag = rig.fc.flight.sh.sag_cell_voltage;
    assert!(sag.abs_diff(410) <= 1, "{sag}");
    let quiet = rig.fc.hw.beeps.len();
    rig.fc.hw.analog.battery = volts(1300);
    rig.run_for(25_000_000);
    assert_eq!(rig.fc.view().battery_state, 2);
    assert_eq!(rig.fc.hw.beeps.len(), quiet);
}

/// Änderungen aus der App erreichen den Regler mit der nächsten SERIAL-Aufgabe.
#[test]
fn app_changes_reach_the_controller() {
    let mut rig = signal_rig(|_| {});
    rig.run_for(BOOT_US);
    let kp = rig.fc.flight.pid.rt.gains[0].kp;
    rig.fc.hw.app_config.get_at_mut::<PidProfiles>(0).pid_0_P *= 2;
    rig.run_for(50_000);
    assert_eq!(rig.fc.flight.pid.rt.gains[0].kp, kp);
    rig.fc.hw.change = Some(ConfigChange::Values);
    rig.run_for(50_000);
    assert_eq!(rig.fc.flight.pid.rt.gains[0].kp, kp);
    rig.fc.hw.change = Some(ConfigChange::Tuning);
    rig.run_for(50_000);
    assert_eq!(rig.fc.flight.pid.rt.gains[0].kp, 2.0 * kp);
    // Mit den Filtern neu eingerichtet läuft der Regler weiter
    rig.fc.hw.change = Some(ConfigChange::Filters);
    rig.run_for(1_000_000);
    assert!(rig.fc.flight.pid.rt.dt > 0.0);
}

/// Knopf «Beschleunigungssensor kalibrieren»: 400 Proben, dann Nullpunkte melden, Sperre aufheben und einmal piepsen.
#[test]
fn acc_calibration_from_the_app() {
    let mut rig = signal_rig(|_| {});
    rig.fc.hw.acc_raw = [30, -50, 2100];
    rig.run_for(BOOT_US);
    let beeps = rig.fc.hw.beeps.len();
    rig.fc.hw.calibrate = true;
    rig.run_for(200_000);
    assert!(rig.fc.hw.calibrated.is_empty());
    assert_ne!(rig.fc.view().arming_disable & disable::CALIBRATING, 0);
    rig.run_for(1_000_000);
    let [(zero, trims)] = rig.fc.hw.calibrated[..] else {
        panic!("{:?}", rig.fc.hw.calibrated);
    };
    assert_eq!(trims, [0, 0]);
    // Die Ausrichtung des Sensors vertauscht höchstens Achsen und Vorzeichen; Z liegt 52 neben 1 g
    let mut sizes = zero.map(i16::abs);
    sizes.sort();
    assert!(
        sizes[0].abs_diff(30) <= 1 && sizes[1].abs_diff(50) <= 1,
        "{zero:?}"
    );
    assert!(sizes[2].abs_diff(52) <= 1, "{zero:?}");
    assert_eq!(rig.fc.view().arming_disable & disable::CALIBRATING, 0);
    assert!(rig.fc.hw.beeps.len() > beeps);
    // Die neuen Nullpunkte gelten sofort
    let acc = rig.fc.view().acc;
    assert!(acc[0].abs() < 2.0 && acc[1].abs() < 2.0, "{acc:?}");
}

/// Knüppel in Kanalreihenfolge Roll, Nick, Gas, Gier für `us`, danach 200 ms Mitte mit Gas unten.
fn hold(rig: &mut Rig, sticks: [u16; 4], us: u32) {
    let keep = rig.fc.hw.channels;
    rig.fc.hw.channels[..4].copy_from_slice(&sticks);
    rig.run_for(us);
    rig.fc.hw.channels = keep;
    rig.run_for(200_000);
}

/// Knüppelbefehle ändern Profile und Trimmung in Regler und App und speichern (rc_controls.c:283-390).
#[test]
fn stick_commands_change_the_settings() {
    const LO: u16 = 1000;
    const CE: u16 = 1500;
    const HI: u16 = 2000;
    let mut rig = signal_rig(|cfg| {
        cfg.get_mut::<SystemConfig>().enableStickProfileSwitch = 1;
        cfg.get_at_mut::<PidProfiles>(1).pid_0_P = 90;
        cfg.get_at_mut::<ControlRateProfiles>(3).rates[0] = 20;
        box_on_aux2(cfg, 12, 1);
    });
    rig.run_for(BOOT_US);
    let system = |rig: &Rig| {
        let ours = *rig.fc.cfg.get::<SystemConfig>();
        let app = rig.fc.hw.app_config.get::<SystemConfig>();
        assert_eq!(ours.pidProfileIndex, app.pidProfileIndex);
        assert_eq!(ours.activeRateProfile, app.activeRateProfile);
        (ours.pidProfileIndex, ours.activeRateProfile)
    };
    let kp = rig.fc.flight.pid.rt.gains[0].kp;
    let p0 = f32::from(rig.fc.cfg.get_at::<PidProfiles>(0).pid_0_P);
    let beeps = rig.fc.hw.beeps.len();
    // Ungespeicherte Eingabe der Befehlszeile, die ein Profilwechsel nicht überschreiben darf
    rig.fc.hw.app_config.get_at_mut::<PidProfiles>(0).pid_0_I = 77;
    // Erst nach 50 ms gilt die Stellung (rc_controls.c:262)
    hold(&mut rig, [CE, HI, LO, LO], 40_000);
    assert_eq!(system(&rig), (0, 0));
    hold(&mut rig, [CE, HI, LO, LO], 400_000);
    assert_eq!(system(&rig), (1, 0));
    let app_profile = rig.fc.hw.app_config.get_at::<PidProfiles>(0);
    assert_eq!(app_profile.pid_0_I, 77);
    assert!((rig.fc.flight.pid.rt.gains[0].kp / kp - 90.0 / p0).abs() < 1e-5);
    assert!(rig.fc.hw.beeps.len() > beeps);
    hold(&mut rig, [LO, CE, HI, CE], 400_000);
    assert_eq!(system(&rig), (1, 3));
    assert!(rig.fc.hw.pilot.iter().all(|c| !c.save && !c.trims));

    hold(&mut rig, [HI, LO, LO, LO], 400_000);
    assert!(rig.fc.hw.pilot.last().unwrap().save);

    // In ANGLE trimmen dieselben Stellungen den Beschleunigungssensor, gespeichert wird beim Loslassen
    rig.fc.hw.channels[5] = 2000;
    rig.run_for(200_000);
    let from = rig.fc.hw.pilot.len();
    hold(&mut rig, [HI, CE, HI, CE], 1_500_000);
    hold(&mut rig, [CE, LO, HI, CE], 400_000);
    rig.run_for(500_000);
    assert_eq!(system(&rig), (1, 3));
    let acc = rig.fc.hw.app_config.get::<PgAccelerometerConfig>();
    let trims = [
        acc.accelerometerTrims_values_roll,
        acc.accelerometerTrims_values_pitch,
    ];
    assert!(trims[0] > 1 && trims[1] < 0, "{trims:?}");
    assert_eq!(rig.fc.acc_cfg.trims, trims);
    assert!(rig.fc.hw.pilot[from].trims);
    assert!(rig.fc.hw.pilot.last().unwrap().save);
}

/// Die Sperren von App und Befehlszeile verhindern das Scharfschalten; die der App entschärft auch
/// (msp.c:4157, cli.c:9170).
#[test]
fn app_and_cli_lock_arming() {
    let mut rig = signal_rig(|_| {});
    rig.run_for(BOOT_US);
    for (locks, bit) in [
        (
            ArmingLocks {
                cli: true,
                ..Default::default()
            },
            disable::CLI,
        ),
        (
            ArmingLocks {
                msp: true,
                ..Default::default()
            },
            disable::MSP,
        ),
    ] {
        rig.fc.hw.locks = locks;
        rig.run_for(50_000);
        rig.fc.hw.channels[4] = 2000;
        rig.run_for(300_000);
        assert!(!rig.fc.flight.sh.armed());
        assert_ne!(rig.fc.view().arming_disable & bit, 0);
        rig.fc.hw.channels[4] = 1000;
        rig.fc.hw.locks = ArmingLocks::default();
        rig.run_for(300_000);
        assert_eq!(rig.fc.view().arming_disable & bit, 0);
    }
    rig.fc.hw.locks.runaway_off = true;
    rig.fc.hw.channels[4] = 2000;
    rig.run_for(300_000);
    assert!(rig.fc.flight.sh.armed());
    assert!(rig.fc.flight.arm.runaway_temporarily_disabled);

    rig.fc.hw.locks.cli = true;
    rig.run_for(100_000);
    assert!(rig.fc.flight.sh.armed());
    rig.fc.hw.locks.msp = true;
    rig.run_for(50_000);
    assert!(!rig.fc.flight.sh.armed());
    assert!(!rig.fc.flight.arm.runaway_temporarily_disabled);
    assert_eq!(
        rig.fc.hw.last_motors,
        [rig.fc.flight.mixer.rt.ends.disarm; 8]
    );
}

/// Beim Anstecken wählt die Zellenzahl das PID-Profil (battery.c:250).
#[test]
fn battery_selects_the_pid_profile() {
    for (forced, expected) in [(0, 2), (4, 0)] {
        let mut rig = battery_rig(|cfg| {
            cfg.get_at_mut::<PidProfiles>(0).auto_profile_cell_count = 6;
            cfg.get_at_mut::<PidProfiles>(2).auto_profile_cell_count = 4;
            cfg.get_at_mut::<BatteryProfiles>(0).forceBatteryCellCount = forced;
        });
        rig.run_for(BOOT_US);
        rig.fc.hw.analog.battery = volts(1640);
        rig.run_for(5_000_000);
        assert_eq!(rig.fc.view().cells, 4);
        assert_eq!(rig.fc.cfg.get::<SystemConfig>().pidProfileIndex, expected);
        let app = rig.fc.hw.app_config.get::<SystemConfig>();
        assert_eq!(app.pidProfileIndex, expected);
    }
}

/// Ein Schalter wechselt das Akkuprofil und damit sofort die Zellenzahl (battery.c:407). Ungespeicherte Eingaben der
/// Befehlszeile in anderen Gruppen bleiben stehen.
#[test]
fn switch_selects_the_battery_profile() {
    let mut rig = battery_rig(|cfg| {
        let r = cfg.get_at_mut::<AdjustmentRanges>(0);
        (r.range_startStep, r.range_endStep) = (0, 48);
        (r.auxChannelIndex, r.auxSwitchChannelIndex) = (3, 3);
        r.adjustmentConfig = 33;
        // Dazu ein Drehregler für die Stärke von HORIZON
        *cfg.get_at_mut::<AdjustmentRanges>(1) = AdjustmentRanges {
            auxSwitchChannelIndex: 4,
            adjustmentConfig: 24,
            ..*cfg.get_at::<AdjustmentRanges>(0)
        };
        cfg.get_at_mut::<BatteryProfiles>(1).forceBatteryCellCount = 3;
    });
    rig.fc.hw.channels[7] = 1000;
    rig.run_for(BOOT_US);
    rig.fc.hw.analog.battery = volts(1640);
    rig.run_for(5_000_000);
    assert_eq!(rig.fc.view().cells, 4);
    rig.fc.hw.app_config.get_mut::<MotorConfig>().kv = 4321;
    // Mit offener Befehlszeile ruht die Verstellung (core.c:1100)
    rig.fc.hw.locks.cli = true;
    rig.run_for(50_000);
    rig.fc.hw.channels[7] = 1500;
    rig.run_for(100_000);
    assert_eq!(rig.fc.view().cells, 4);
    rig.fc.hw.locks.cli = false;
    rig.run_for(100_000);
    assert_eq!(rig.fc.view().cells, 3);
    rig.fc.hw.channels[8] = 1900;
    rig.run_for(100_000);
    let app = &rig.fc.hw.app_config;
    let strength = rig.fc.cfg.get_at::<PidProfiles>(0).pid_3_D;
    assert!(strength > 150, "{strength}");
    assert_eq!(app.get_at::<PidProfiles>(0).pid_3_D, strength);
    assert_eq!(app.get::<SystemConfig>().activeBatteryProfile, 1);
    assert_eq!(app.get::<MotorConfig>().kv, 4321);
    assert_ne!(rig.fc.cfg.get::<MotorConfig>().kv, 4321);
}

/// Eine in der App geänderte Verstellzeile gilt ohne Speichern, sobald die Listen neu entstehen (msp.c:3209).
#[test]
fn app_changes_an_adjustment_range() {
    let mut rig = signal_rig(|_| {});
    rig.run_for(BOOT_US);
    rig.fc.hw.channels[7] = 2000;
    let r = rig.fc.hw.app_config.get_at_mut::<AdjustmentRanges>(4);
    (r.range_startStep, r.range_endStep) = (0, 48);
    (r.auxChannelIndex, r.auxSwitchChannelIndex) = (3, 3);
    r.adjustmentConfig = 12;
    for (change, profile) in [(ConfigChange::Values, 0), (ConfigChange::Ranges, 2)] {
        rig.fc.hw.change = Some(change);
        rig.run_for(100_000);
        let active = rig.fc.cfg.get::<SystemConfig>().activeRateProfile;
        assert_eq!(active, profile, "{change:?}");
    }
}

/// Die Hauptschleife legt Raten und Zeiten für `status` und `tasks` ab; nach der Ausgabe beginnen die
/// Höchstwerte neu.
#[test]
fn live_values_for_status_and_tasks() {
    use bf_core::live_status::{collect, show_tasks, LiveStatus};
    struct Text(String);
    impl bf_cli::print::Out for Text {
        fn put(&mut self, b: u8) {
            self.0.push(b as char);
        }
        fn flush(&mut self) {}
    }
    let mut rig = Rig::new(125, 1);
    rig.fc.hw.serial_cost_us = 30;
    rig.run_for(1_500_000);
    let mut app = bf_core::app::App::new();
    app.cfg.copy_from(&rig.fc.cfg);
    let collect = |live: &mut LiveStatus, rig: &mut Rig| {
        collect(live, &rig.fc.flight.rc, &mut rig.sched);
    };
    collect(&mut app.live_status, &mut rig);
    let live = &app.live_status;
    let numbers: Vec<u8> = live.tasks.iter().map(|t| t.id).collect();
    assert!(numbers.is_sorted(), "{numbers:?}");
    let task = |id: u8| live.tasks.iter().find(|t| t.id == id).unwrap();
    assert_eq!((task(2).name, task(7).name), ("GYRO", "RX"));
    assert!(task(2).enabled && (1240..1260).contains(&task(2).average_delta_10th_us));
    assert!(task(4).runs > 11_000);
    assert!(live.rx.rate_valid && live.rx.rate_hz > 20.0);
    assert!(live.rx.setpoint.0 > 0);

    let slowest = |rig: &Rig| rig.sched.info(id::SERIAL).max_execution_time_us;
    assert!(slowest(&rig) >= 30 && task(8).max_us >= 30);

    let mut out = Text(String::new());
    show_tasks(&mut app, 1500, &mut out);
    assert!(out.0.contains("02 - (           GYRO)   "), "{}", out.0);
    assert!(slowest(&rig) >= 30);
    collect(&mut app.live_status, &mut rig);
    assert_eq!(slowest(&rig), 0);
    // Nur einmal nach jeder Ausgabe
    rig.run_for(100_000);
    collect(&mut app.live_status, &mut rig);
    assert!(slowest(&rig) >= 30);
}

/// `battery_profile 1` in der Befehlszeile gilt sofort, auch für die Akkuüberwachung (`changeBatteryProfile`).
#[test]
fn cli_selects_the_battery_profile() {
    let mut rig = battery_rig(|cfg| {
        cfg.get_at_mut::<BatteryProfiles>(1).forceBatteryCellCount = 3;
    });
    rig.run_for(BOOT_US);
    rig.fc.hw.analog.battery = volts(1640);
    rig.run_for(5_000_000);
    assert_eq!(rig.fc.view().cells, 4);
    rig.fc.hw.app_config.copy_from(&rig.fc.cfg);
    let system = rig.fc.hw.app_config.get_mut::<SystemConfig>();
    system.activeBatteryProfile = 1;
    rig.fc.hw.change = Some(ConfigChange::Values);
    rig.run_for(100_000);
    assert_eq!(rig.fc.view().cells, 3);
}

/// Drehzahlen wie nach `updateDshotTelemetry`, alle vier Motoren gleich schnell.
fn speeds(hz: f32, all_active: bool) -> MotorSpeeds {
    MotorSpeeds {
        hz: [hz, hz, hz, hz, 0.0, 0.0, 0.0, 0.0],
        count: 4,
        min_hz: hz,
        average_rpm: hz * 60.0,
        all_active,
    }
}

/// Grösster Ausschlag der gefilterten Drehrate bei einer Schwingung mit 250 Hz.
fn vibration_after_filter(motor: Option<MotorSpeeds>) -> f32 {
    // Ohne dynamische Kerben, die der Schwingung sonst selbst folgen
    let mut cfg = test_config();
    cfg.get_mut::<bf_config::gen_pg::DynNotchConfig>()
        .dyn_notch_count = 0;
    let mut rig = Rig::with_config(cfg, 125, 1, 0);
    rig.fc.gyro.start_calibration(false);
    rig.run_for(2_000_000); // ruhig liegen
    assert!(rig.fc.gyro.is_calibrated());
    rig.fc.hw.speeds = motor;
    rig.fc.hw.vibration_hz = 250.0;
    rig.run_for(500_000);
    let mut peak = 0.0f32;
    for _ in 0..400 {
        rig.run_for(125);
        peak = rig
            .fc
            .gyro
            .filtered
            .iter()
            .fold(peak, |p, v| p.max(v.abs()));
    }
    peak
}

/// C: `taskFiltering` (core.c:1587): Die Drehzahlen führen die Kerben des RPM-Filters.
#[test]
fn rpm_filter_follows_the_motors() {
    let without = vibration_after_filter(None);
    let matching = vibration_after_filter(Some(speeds(250.0, true)));
    let elsewhere = vibration_after_filter(Some(speeds(420.0, true)));
    assert!(without > 5.0, "Schwingung fehlt: {without}");
    assert!(matching < without * 0.1, "{matching} gegen {without}");
    assert!(elsewhere > without * 0.5, "{elsewhere} gegen {without}");
}

/// Kleinste und mittlere Drehzahl erreichen Leerlaufregelung und Anzeige; fehlt ein
/// Regler, sperrt `ARMING_DISABLED_DSHOT_TELEM` (core.c:502) bis er antwortet.
#[test]
fn missing_speeds_lock_arming() {
    let mut rig = Rig::new(125, 1);
    rig.fc.hw.speeds = Some(speeds(180.0, false));
    rig.run_for(2_500_000);
    let locked = |rig: &Rig| rig.fc.flight.sh.arming_disabled & disable::DSHOT_TELEM != 0;
    assert!(locked(&rig));
    assert_eq!(rig.fc.flight.sh.min_motor_hz, 180.0);
    assert_eq!(rig.fc.flight.sh.motor_rpm_average, 180.0 * 60.0);
    rig.fc.hw.speeds = Some(speeds(180.0, true));
    rig.run_for(300_000);
    assert!(!locked(&rig));
}

fn telemetry_rig(change: impl FnOnce(&mut Config)) -> Rig {
    let mut rig = battery_rig(|cfg| {
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::TELEMETRY;
        change(cfg);
    });
    let used = rig.fc.telemetry_used();
    rig.sched.set_enabled(id::TELEMETRY, used);
    rig
}

/// Nutzdaten der Rahmen einer Art seit dem letzten Aufruf, Prüfsumme geprüft.
fn take_frames(rig: &mut Rig) -> Vec<(u32, u8, Vec<u8>)> {
    std::mem::take(&mut rig.fc.hw.telemetry)
        .into_iter()
        .map(|(at, f)| {
            assert_eq!((f[0], usize::from(f[1])), (0xC8, f.len() - 2), "{f:02x?}");
            let crc = f[2..].iter().fold(0u8, |crc, &b| {
                (0..8).fold(
                    crc ^ b,
                    |c, _| if c & 0x80 != 0 { c << 1 ^ 0xD5 } else { c << 1 },
                )
            });
            assert_eq!(crc, 0, "{f:02x?}");
            (at, f[2], f[3..f.len() - 1].to_vec())
        })
        .collect()
}

/// Der Sender bekommt Akku, Lage und Flugmodus, jede Art 10-mal je Sekunde (`CRSF_CYCLETIME_US`).
#[test]
fn radio_gets_battery_and_mode() {
    let mut rig = telemetry_rig(|cfg| {
        cfg.get_mut::<CurrentSensorADCConfig>().scale = 100;
    });
    rig.fc.hw.analog.battery = volts(1640);
    rig.fc.hw.analog.current = 1241;
    rig.run_for(25_000_000);
    take_frames(&mut rig);
    rig.run_for(2_000_000);
    let frames = take_frames(&mut rig);
    let of = |kind: u8| -> Vec<&Vec<u8>> {
        frames
            .iter()
            .filter(|f| f.1 == kind)
            .map(|f| &f.2)
            .collect()
    };
    // Akku, Lage, Höhe, Flugmodus, Lebenszeichen
    for kind in [0x08, 0x1E, 0x09, 0x21, 0x0B] {
        assert!(
            (17..=21).contains(&of(kind).len()),
            "{kind:#x}: {}",
            of(kind).len()
        );
    }
    assert!(frames.windows(2).all(|w| w[1].0 - w[0].0 >= 20_000));
    let view = rig.fc.view();
    let battery = of(0x08);
    let battery = battery.last().unwrap();
    assert_eq!(battery[..2], [0, 164], "{battery:?}"); // 16,4 V
    assert_eq!(battery[2..4], 999u16.to_be_bytes()); // 99,9 A
    let used = i32::from_be_bytes([0, battery[4], battery[5], battery[6]]);
    assert!(used > 0 && view.mah - used <= 3, "{used} {}", view.mah);
    assert_eq!(*of(0x21)[0], b"AIR*\0");

    rig.hover(1400);
    take_frames(&mut rig);
    rig.run_for(300_000);
    let frames = take_frames(&mut rig);
    let mode = frames.iter().find(|f| f.1 == 0x21).unwrap();
    assert_eq!(mode.2, b"AIR\0");
}

/// C: `taskTelemetry` ruht in der Befehlszeile und ohne `FEATURE_TELEMETRY`.
#[test]
fn telemetry_is_silent_in_cli_and_without_its_feature() {
    let mut rig = telemetry_rig(|_| {});
    rig.run_for(500_000);
    assert!(!take_frames(&mut rig).is_empty());
    rig.fc.hw.locks.cli = true;
    rig.run_for(500_000);
    assert!(take_frames(&mut rig).is_empty());

    let off = telemetry_rig(|cfg| {
        cfg.get_mut::<FeatureConfig>().enabledFeatures &= !feature::TELEMETRY;
    });
    assert!(!off.fc.telemetry_used());
    let sbus = telemetry_rig(|cfg| cfg.get_mut::<RxConfig>().serialrx_provider = 2);
    assert!(!sbus.fc.telemetry_used());
}

/// Die Gerätefrage des Senders wird genau einmal beantwortet.
#[test]
fn device_ping_is_answered_once() {
    let mut rig = telemetry_rig(|_| {});
    rig.run_for(500_000);
    assert!(take_frames(&mut rig).iter().all(|f| f.1 != 0x29));
    let mut ping = vec![0xC8, 4, 0x28, 0x00, 0xEA];
    let crc = ping[2..].iter().fold(0u8, |crc, &b| {
        (0..8).fold(
            crc ^ b,
            |c, _| if c & 0x80 != 0 { c << 1 ^ 0xD5 } else { c << 1 },
        )
    });
    ping.push(crc);
    rig.fc.hw.extra_rx = ping;
    let asked = rig.now_us();
    rig.run_for(500_000);
    let answers: Vec<_> = take_frames(&mut rig)
        .into_iter()
        .filter(|f| f.1 == 0x29)
        .collect();
    assert_eq!(answers.len(), 1);
    assert!(answers[0].0 - asked < 20_000);
    assert_eq!(answers[0].2[..13], *b"\xEA\xC8Betaflight:");
}

/// Akku, Timer und Warnungen an festen Stellen, NTSC.
fn osd_rig(change: impl FnOnce(&mut Config)) -> (Rig, SharedChip) {
    let mut chip = OsdChip::new();
    chip.stat = 2;
    let chip = Rc::new(RefCell::new(SimSpi::new(chip, false)));
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::OSD;
    let bat = cfg.get_mut::<BatteryConfig>();
    (bat.voltageMeterSource, bat.currentMeterSource) = (1, 1);
    let osd = cfg.get_mut::<OsdConfig>();
    (osd.displayPortDevice, osd.framerate_hz, osd.osdProfileIndex) = (1, 12, 1);
    osd.enabled_stats = 0;
    let positions = &mut cfg.get_mut::<OsdElementConfig>().item_pos;
    positions.fill(0);
    positions[usize::from(item::MAIN_BATT_VOLTAGE)] = at(2, 3);
    positions[usize::from(item::FLYMODE)] = at(20, 5);
    change(&mut cfg);
    let mut rig = Rig::with_osd(cfg, 125, 1, 0, Some(&chip));
    let tasks = rig.fc.power_tasks();
    rig.sched.set_enabled(id::BATTERY_VOLTAGE, true);
    rig.sched.reschedule(
        id::BATTERY_VOLTAGE,
        (1_000_000 / tasks.voltage_hz) as i32,
        &rig.clk,
    );
    rig.sched.set_enabled(id::BATTERY_ALERTS, true);
    let used = rig.fc.osd_used();
    rig.sched.set_enabled(id::OSD, used);
    rig.fc.hw.analog.vref_mv = 3300;
    (rig, chip)
}

/// Lage im ersten Profil
fn at(x: u16, y: u16) -> u16 {
    1 << 11 | y << 5 | x
}

fn row(chip: &SharedChip, y: usize) -> String {
    let chip = chip.borrow();
    chip.chip.screen[y * 30..][..30]
        .iter()
        .map(|&c| {
            if (32..127).contains(&c) {
                c as char
            } else {
                '~'
            }
        })
        .collect()
}

fn screen(chip: &SharedChip) -> String {
    (0..13).map(|y| row(chip, y) + "\n").collect()
}

/// Startbild, dann die Akkuspannung im Videobild; beim Scharfschalten `ARMED`. Der Regler behält seinen Takt.
#[test]
fn battery_voltage_appears_on_the_video() {
    let (mut rig, chip) = osd_rig(|_| {});
    assert!(rig.fc.osd_used());
    rig.fc.hw.analog.battery = volts(415);
    rig.run_for(2_000_000);
    assert!(screen(&chip).contains("V2026.12.2"), "{}", screen(&chip));
    rig.run_for(BOOT_US - 2_000_000);
    rig.run_for(2_000_000);
    assert_eq!(&row(&chip, 3)[3..8], "4.15~", "{}", screen(&chip));
    assert_eq!(&row(&chip, 5)[20..24], "AIR ", "{}", screen(&chip));
    assert!(!screen(&chip).contains("V2026"), "{}", screen(&chip));

    let before = rig.run_counts();
    rig.fc.hw.analog.battery = volts(355);
    rig.run_for(4_000_000);
    assert_eq!(&row(&chip, 3)[3..8], "3.55~", "{}", screen(&chip));
    let runs = deltas(&before, &rig.run_counts());
    assert!(within_2pct(runs[id::PID], 32_000), "{runs:?}");
    assert!(runs[id::OSD] > 48 * 8, "{runs:?}");

    rig.fc.hw.channels[4] = 2000;
    rig.run_for(400_000);
    assert!(rig.fc.flight.sh.armed());
    assert!(screen(&chip).contains("ARMED"), "{}", screen(&chip));
    rig.run_for(1_000_000);
    assert!(!screen(&chip).contains("ARMED"), "{}", screen(&chip));
    assert_eq!(&row(&chip, 3)[3..8], "3.55~");
}

/// Ohne Baustein und ohne `FEATURE_OSD` läuft nichts; geänderte Lagen gelten sofort.
#[test]
fn osd_follows_hardware_and_settings() {
    let (mut rig, chip) = osd_rig(|_| {});
    rig.fc.hw.analog.battery = volts(415);
    rig.run_for(7_000_000);
    let app = &mut rig.fc.hw.app_config;
    app.copy_from(&rig.fc.cfg);
    let positions = &mut app.get_mut::<OsdElementConfig>().item_pos;
    positions[usize::from(item::MAIN_BATT_VOLTAGE)] = 0;
    positions[usize::from(item::AVG_CELL_VOLTAGE)] = at(10, 9);
    rig.fc.hw.change = Some(ConfigChange::Values);
    rig.run_for(1_000_000);
    assert_eq!(row(&chip, 3).trim(), "", "{}", screen(&chip));
    assert_eq!(&row(&chip, 9)[11..16], "4.15~", "{}", screen(&chip));

    assert!(!Rig::new(125, 1).fc.osd_used());
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= feature::OSD;
    cfg.get_mut::<OsdConfig>().displayPortDevice = 1;
    cfg.get_mut::<VcdProfile>().video_system = 3; // HD
    assert!(!bf_core::osd_screen::wanted(&cfg));
    cfg.get_mut::<VcdProfile>().video_system = 0;
    assert!(bf_core::osd_screen::wanted(&cfg));
    cfg.get_mut::<OsdConfig>().displayPortDevice = 3;
    assert!(!bf_core::osd_screen::wanted(&cfg));
    cfg.get_mut::<OsdConfig>().displayPortDevice = 2;
    cfg.get_mut::<FeatureConfig>().enabledFeatures &= !feature::OSD;
    assert!(!bf_core::osd_screen::wanted(&cfg));
}

/// C: `osdInit` schiebt Elemente ausserhalb auf den Rand und lässt Profile und Darstellung stehen.
#[test]
fn canvas_keeps_elements_inside() {
    let mut cfg = test_config();
    let positions = &mut cfg.get_mut::<OsdElementConfig>().item_pos;
    positions[0] = 0xC000 | 5 << 11 | 15 << 5 | 31;
    positions[1] = 1 << 11 | 1 << 10 | 4 << 5 | 20; // Spalte 52
    positions[2] = at(29, 12);
    bf_core::osd::fit_canvas(&mut cfg, (30, 13));
    let positions = &cfg.get::<OsdElementConfig>().item_pos;
    assert_eq!(positions[0], 0xC000 | 5 << 11 | 12 << 5 | 29);
    assert_eq!(positions[1], 1 << 11 | 4 << 5 | 29);
    assert_eq!(positions[2], at(29, 12));
    let osd = cfg.get::<OsdConfig>();
    assert_eq!((osd.canvas_cols, osd.canvas_rows), (30, 13));
}

/// Ein Horizont im Bild verlangt den kalibrierten Beschleunigungssensor (core.c:339).
#[test]
fn osd_horizon_needs_a_calibrated_accelerometer() {
    for (horizon, locked) in [(0, false), (at(8, 2), true)] {
        let (mut rig, _chip) = osd_rig(|cfg| {
            cfg.get_mut::<PgAccelerometerConfig>()
                .accZero_values_calibrationCompleted = 0;
            // Nur der Schalter zum Scharfschalten; ANGLE verlangt den Sensor von sich aus.
            for i in 0..cfg.count::<ModeActivationConditions>() {
                let mode = cfg.get_at_mut::<ModeActivationConditions>(i);
                if mode.modeId != 0 {
                    (mode.range_startStep, mode.range_endStep) = (0, 0);
                }
            }
            cfg.get_mut::<OsdElementConfig>().item_pos[usize::from(item::ARTIFICIAL_HORIZON)] =
                horizon;
        });
        rig.run_for(BOOT_US);
        let flags = rig.fc.view().arming_disable;
        assert_eq!(flags & disable::ACC_CALIBRATION != 0, locked, "{flags:#x}");
    }
}

/// `vtx_type`: 3 SmartAudio, 4 Tramp
const SMARTAUDIO: u8 = 3;
const TRAMP: u8 = 4;

/// Videosender an UART2 mit Raceband (Band 5), gewünscht R4 mit der zweiten Leistungsstufe.
fn vtx_config(cfg: &mut Config, vtx_type: u8, factory: bool) {
    let settings = cfg.get_mut::<VtxSettingsConfig>();
    (settings.vtx_uart, settings.vtx_type) = (52, vtx_type);
    (settings.band, settings.channel, settings.power) = (5, 4, 2);
    let table = cfg.get_mut::<VtxTableConfig>();
    (table.bands, table.channels, table.powerLevels) = (5, 8, 3);
    table.frequency[32..40].copy_from_slice(&[5658, 5695, 5732, 5769, 5806, 5843, 5880, 5917]);
    table.bandLetters[4] = b'R';
    table.isFactoryBand[4] = u8::from(factory);
    for (i, name) in table.channelNames.chunks_mut(2).enumerate() {
        name[0] = b'1' + i as u8;
    }
    let values = if vtx_type == TRAMP {
        [25, 200, 600]
    } else {
        [0, 1, 2]
    };
    table.powerValues[..3].copy_from_slice(&values);
    table.powerLabels[..12].copy_from_slice(b"25\x00\x00200\x00600\x00");
}

/// OSD mit dem Videosender-Element.
fn vtx_rig(change: impl FnOnce(&mut Config)) -> (Rig, SharedChip) {
    osd_rig(|cfg| {
        cfg.get_mut::<OsdElementConfig>().item_pos[usize::from(item::VTX_CHANNEL)] = at(2, 9);
        change(cfg);
    })
}

fn device(rig: &Rig) -> &SimVtx {
    rig.fc.hw.vtx.as_ref().expect("Videosender")
}

/// Das Gerät antwortet, wird auf Raceband 4 gestellt, das OSD zeigt ihn, der PID-Takt bleibt.
#[test]
fn smartaudio_sets_the_channel_and_the_osd_shows_it() {
    let (mut rig, chip) = vtx_rig(|cfg| vtx_config(cfg, SMARTAUDIO, true));
    assert!(rig.fc.vtx_used());
    // C: `vtxInit` trägt die Frequenz zu Band und Kanal ein und speichert.
    assert_eq!(rig.fc.hw.app_config.get::<VtxSettingsConfig>().freq, 5769);
    rig.run_for(6_000_000);
    let sim = device(&rig);
    assert_eq!((sim.channel, sim.power), (35, 1), "{:02x?}", sim.sent);
    assert!((4800..=4950).contains(&sim.baud));
    assert!(row(&chip, 9).contains("R:4:200"), "{}", screen(&chip));
    let report = rig.fc.hw.vtx_report.expect("Zustand");
    assert_eq!((report.kind, report.ready, report.pit), (3, true, false));
    // `MSP2_GET_VTX_DEVICE_STATUS`: Typ, bereit, Band und Kanal, Stufe, Frequenz
    assert_eq!(report.status[..10], [3, 1, 1, 5, 4, 1, 2, 1, 0x89, 0x16]);
    let before = rig.run_counts();
    rig.run_for(1_000_000);
    let runs = deltas(&before, &rig.run_counts());
    assert!(within_2pct(runs[id::PID], 8000), "{}", runs[id::PID]);
    assert!(
        (4..=6).contains(&runs[id::VTXCTRL]),
        "{}",
        runs[id::VTXCTRL]
    );
}

/// Ohne UART gibt es kein Gerät; belegt der Empfänger ihn, wird er nicht ein zweites Mal geöffnet.
#[test]
fn vtx_needs_a_free_uart() {
    let (mut rig, chip) = vtx_rig(|cfg| {
        vtx_config(cfg, SMARTAUDIO, true);
        cfg.get_mut::<VtxSettingsConfig>().vtx_uart = -1;
    });
    assert!(!rig.fc.vtx_used() && rig.fc.hw.vtx.is_none());
    rig.run_for(6_000_000);
    assert!(rig.fc.hw.vtx_report.is_none());
    assert_eq!(rig.run_counts()[id::VTXCTRL], 0);
    assert!(row(&chip, 9).contains("?:?:?"), "{}", screen(&chip));

    let mut cfg = test_config();
    vtx_config(&mut cfg, SMARTAUDIO, true);
    assert_eq!(port_settings(&cfg, Some(2)), None);
    let sa = port_settings(&cfg, Some(1)).unwrap();
    assert_eq!((sa.id, sa.baud, sa.two_stop_bits), (2, 4800, true));
    // C: SmartAudio immer im Eindrahtbetrieb, `vtx_halfduplex` gilt nur für Tramp.
    for half in [0, 1] {
        cfg.get_mut::<VtxConfig>().halfDuplex = half;
        assert!(port_settings(&cfg, None).unwrap().half_duplex);
        cfg.get_mut::<VtxSettingsConfig>().vtx_type = TRAMP;
        let tramp = port_settings(&cfg, None).unwrap();
        assert_eq!((tramp.baud, tramp.two_stop_bits), (9600, false));
        assert_eq!((tramp.half_duplex, tramp.smart_audio), (half != 0, false));
        cfg.get_mut::<VtxSettingsConfig>().vtx_type = SMARTAUDIO;
    }
    cfg.get_mut::<VtxSettingsConfig>().vtx_type = 0xFF;
    assert_eq!(port_settings(&cfg, None), None);
}

/// C: `vtxUpdate` tut in der Befehlszeile nichts (vtx.c:259).
#[test]
fn vtx_is_silent_in_the_cli() {
    let (mut rig, _chip) = vtx_rig(|cfg| vtx_config(cfg, SMARTAUDIO, true));
    rig.fc.hw.locks.cli = true;
    rig.run_for(3_000_000);
    assert!(device(&rig).sent.is_empty());
    rig.fc.hw.locks.cli = false;
    rig.run_for(3_000_000);
    assert_eq!(device(&rig).channel, 35);

    // `exit noreboot`: Die Einstellungen der Befehlszeile gelten danach.
    rig.fc.hw.app_config.copy_from(&rig.fc.cfg);
    rig.fc.hw.app_config.get_mut::<VtxSettingsConfig>().channel = 6;
    rig.fc.hw.vtx_request = Some(VtxRequest {
        sync_settings: true,
        ..Default::default()
    });
    rig.run_for(2_000_000);
    assert_eq!(device(&rig).channel, 37);
}

/// Änderungen der App kommen im laufenden Betrieb an.
#[test]
fn vtx_follows_the_app() {
    let (mut rig, chip) = vtx_rig(|cfg| vtx_config(cfg, SMARTAUDIO, true));
    rig.run_for(6_000_000);
    rig.fc.hw.app_config.copy_from(&rig.fc.cfg);
    rig.fc.hw.app_config.get_mut::<VtxSettingsConfig>().channel = 1;
    rig.fc.hw.change = Some(ConfigChange::Values);
    rig.run_for(2_000_000);
    assert_eq!(device(&rig).channel, 32);
    assert!(row(&chip, 9).contains("R:1:200"), "{}", screen(&chip));

    // Die Tabelle gilt wie in C erst nach dem Speichern (msp.c:484).
    rig.fc.hw.app_config.get_mut::<VtxTableConfig>().bandLetters[4] = b'Q';
    rig.fc.hw.change = Some(ConfigChange::Values);
    rig.run_for(2_000_000);
    assert!(row(&chip, 9).contains("R:1:200"), "{}", screen(&chip));
    rig.fc.hw.vtx_request = Some(VtxRequest {
        reload_table: true,
        ..Default::default()
    });
    rig.run_for(2_000_000);
    assert!(row(&chip, 9).contains("Q:1:200"), "{}", screen(&chip));
}

/// Schalter und Knüppel wählen Band und Kanal, auch in der App; scharf bleibt der Kanal.
#[test]
fn vtx_switches_and_sticks() {
    let (mut rig, _chip) = vtx_rig(|cfg| {
        vtx_config(cfg, SMARTAUDIO, true);
        let vtx = cfg.get_mut::<VtxConfig>();
        vtx.vtxChannelActivationConditions_0_auxChannelIndex = 1;
        vtx.vtxChannelActivationConditions_0_channel = 2;
        vtx.vtxChannelActivationConditions_0_range_startStep = 32;
        vtx.vtxChannelActivationConditions_0_range_endStep = 48;
    });
    let app = |rig: &Rig| rig.fc.hw.app_config.get::<VtxSettingsConfig>().channel;
    rig.run_for(BOOT_US);
    assert_eq!(device(&rig).channel, 35);
    // Knüppel: Kanal hoch (rc_controls.c:408)
    hold(&mut rig, [2000, 1500, 2000, 2000], 400_000);
    rig.run_for(2_000_000);
    assert_eq!((app(&rig), device(&rig).channel), (5, 36));
    rig.fc.hw.channels[5] = 2000;
    rig.run_for(2_000_000);
    assert_eq!((app(&rig), device(&rig).channel), (2, 33));

    rig.fc.hw.channels[4] = 2000;
    rig.run_for(500_000);
    assert!(rig.fc.flight.sh.armed());
    rig.fc.hw.channels[5] = 1000;
    let sent = device(&rig).sent.len();
    rig.run_for(2_000_000);
    // C: scharf und nichts offen, dann geht nichts hinaus (vtx.c:302).
    assert_eq!(device(&rig).sent.len(), sent);
}

/// BOXVTXPITMODE mit `vtx_pit_mode_freq` stellt die Pit-Frequenz ein, BOXVTXCONTROLDISABLE hält alles an.
#[test]
fn vtx_mode_switches() {
    let (mut rig, _chip) = vtx_rig(|cfg| {
        vtx_config(cfg, SMARTAUDIO, true);
        cfg.get_mut::<VtxSettingsConfig>().pitModeFreq = 5584;
        box_on_aux2(cfg, 12, BoxId::VtxPitMode as u8);
    });
    rig.run_for(6_000_000);
    assert_eq!(device(&rig).mode & 1, 0);
    rig.fc.hw.channels[5] = 2000;
    rig.run_for(3_000_000);
    let sim = device(&rig);
    assert_eq!((sim.mode & 1, sim.freq, sim.power), (1, 5584, 0));
    rig.fc.hw.channels[5] = 1000;
    rig.run_for(3_000_000);
    assert_eq!((device(&rig).mode & 1, device(&rig).channel), (0, 35));

    let (mut rig, chip2) = vtx_rig(|cfg| {
        vtx_config(cfg, SMARTAUDIO, true);
        box_on_aux2(cfg, 12, BoxId::VtxControlDisable as u8);
    });
    rig.fc.hw.channels[5] = 2000;
    rig.run_for(6_000_000);
    assert!(device(&rig).sent.is_empty(), "{:02x?}", device(&rig).sent);
    assert!(row(&chip2, 9).contains(":D"), "{}", screen(&chip2));
}

/// Tramp stellt bei eigenen Bändern Frequenz und Leistung ein.
#[test]
fn tramp_sets_frequency_and_power() {
    let (mut rig, chip) = vtx_rig(|cfg| vtx_config(cfg, TRAMP, false));
    rig.run_for(8_000_000);
    let sim = device(&rig);
    assert_eq!((sim.freq, sim.mw, sim.baud), (5769, 200, 9600));
    assert!(row(&chip, 9).contains("R:4:200"), "{}", screen(&chip));

    // Pit-Modus aus `MSP_SET_VTX_CONFIG` (msp.c:3912)
    rig.fc.hw.vtx_request = Some(VtxRequest {
        pit_mode: Some(1),
        ..Default::default()
    });
    rig.run_for(2_000_000);
    let pit = |f: &Vec<u8>| f[1] == b'I' && f[2] == 0;
    assert!(device(&rig).sent.iter().any(pit));
    assert!(rig.fc.hw.vtx_report.is_some_and(|r| r.pit));
}
