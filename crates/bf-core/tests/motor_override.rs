// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/msp/msp.c (MSP_SET_MOTOR),
// src/main/cli/cli.c (cliMotor, cliExit), src/main/fc/tasks.c
// (taskHandleSerial, checkUsbLinkLost)
//! T-1812: Motorwerte aus App und Befehlszeile, Rücksetzen bei USB-Verlust
//! (REQ-SAFE-001).
//!
//! MSP-Rahmen und CLI-Befehle laufen über `Port::process` in der
//! Testhardware unter `Fc`; der SERIAL-Task holt den wartenden Auftrag ab
//! und schreibt `motor_disarmed`. Die Mixer-Ausgabe kommt aus einem
//! `pid_step` im unscharfen Zustand (`apply_mix` gibt dann
//! `motor_disarmed` aus). Getestet gegen die Zahlen aus
//! `motorConvertFromExternal` (`bf_flight::motor_range`), je für DShot,
//! DShot mit 3D und PWM.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use bf_config::gen_pg::{FeatureConfig, MixerConfig, MotorConfig};
use bf_config::pg::{find, Config, PgState};
use bf_core::app::App;
use bf_core::fc::{id, Fc, FcHw, Sample, TASKS};
use bf_core::flight::{Env, Order};
use bf_core::motor_override::{from_external, MotorOverride};
use bf_core::port::{Port, Serial};
use bf_core::sched::run::GyroSync;
use bf_core::sched::Scheduler;
use bf_flight::dyn_notch::DynNotchConfig;
use bf_flight::motor_range::{dshot_from_external, is_dshot};
use bf_flight::rpm_filter::RpmFilterConfig;
use bf_flight::shared::{arming, feature};
use bf_hal_api::clock::Clock;
use bf_msp::flight::FlightView;
use bf_oracle_fc::flight::test_config;
use bf_sensors::acceleration::Acceleration;
use bf_sensors::alignment::{
    matrix_from_decidegrees, BoardAlignment, SensorAlign, SensorOrientation,
};
use bf_sensors::gyro::{Gyro, GyroSetup};
use bf_sensors::gyro_config::{
    board_alignment_degrees, AccelerometerConfig, GyroConfig, GyroDeviceConfig,
};

/// C: `MSP_SET_MOTOR` (`msp_protocol.h:250`).
const MSP_SET_MOTOR: u8 = 214;
/// C: `MOTOR_PROTOCOL_PWM` (`motor_types.h:39`).
const PROTOCOL_PWM: u8 = 0;
/// C: `MOTOR_PROTOCOL_DSHOT600` (`motor_types.h:46`).
const PROTOCOL_DSHOT600: u8 = 7;
/// C: `MIXER_QUADX` (`mixer.h`), 4 Motoren.
const MIXER_QUADX: u8 = 3;
/// Regler-Taktzeit der Testhardware (nur für den Aufbau, der PID-Task
/// läuft nicht).
const STEP_US: u32 = 125;
/// Periode des SERIAL-Tasks (100 Hz, tasks.c).
const SERIAL_US: u32 = 10_000;

/// Serielle Schnittstelle der Testhardware: Eingangswarte­schlange und
/// Ausgabe­puffer.
#[derive(Default)]
struct MockSerial {
    input: VecDeque<u8>,
    output: Vec<u8>,
}

impl MockSerial {
    fn feed(&mut self, data: &[u8]) {
        self.input.extend(data.iter().copied());
    }

    fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }
}

impl Serial for MockSerial {
    fn read(&mut self) -> Option<u8> {
        self.input.pop_front()
    }

    fn available(&self) -> usize {
        self.input.len()
    }

    fn write(&mut self, data: &[u8]) -> usize {
        self.output.extend_from_slice(data);
        data.len()
    }

    fn write_all(&mut self, data: &[u8]) {
        self.output.extend_from_slice(data);
    }

    fn tx_free(&self) -> usize {
        4096
    }

    fn is_drained(&self) -> bool {
        true
    }

    fn is_connected(&self) -> bool {
        true
    }
}

/// MSP-V1-Rahmen, Richtung Befehl (`$M<`), wie in `tests/port.rs`.
fn frame(cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![b'$', b'M', b'<', payload.len() as u8, cmd];
    let mut checksum = payload.len() as u8 ^ cmd;
    out.extend_from_slice(payload);
    for b in payload {
        checksum ^= *b;
    }
    out.push(checksum);
    out
}

/// Nutzlast aus u16-Werten (little-endian wie `sbufReadU16`).
fn u16_payload(values: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Stellt Mixer, Protokoll und 3D in einer Konfiguration ein; gilt für
/// die Konfiguration des `Fc` wie die der `App` gleichermassen.
fn patch(cfg: &mut Config, protocol: u8, f3d: bool) {
    cfg.get_mut::<MixerConfig>().mixerMode = MIXER_QUADX;
    cfg.get_mut::<MotorConfig>().dev_motorProtocol = protocol;
    let features = &mut cfg.get_mut::<FeatureConfig>().enabledFeatures;
    if f3d {
        *features |= feature::F3D;
    } else {
        *features &= !feature::F3D;
    }
}

/// Bytes einer Parametergruppe, wie in `tests/fc.rs`.
fn group(cfg: &Config, pgn: u16) -> Option<&[u8]> {
    let idx = find(pgn)?;
    if cfg.state(idx) == PgState::Unported {
        return None;
    }
    Some(cfg.bytes(idx))
}

/// Gyro und Beschleunigung aus der Konfiguration wie in `tests/fc.rs`
/// (`make_sensors`); die Sensor-Tasks laufen in diesem Prüfstand nicht.
fn make_sensors(cfg: &Config) -> (Gyro, Acceleration, AccelerometerConfig) {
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
        sample_looptime_us: STEP_US,
        target_looptime_us: STEP_US,
        max_yaw_rate: 1998,
    });
    let acc = Acceleration::new(&acc_cfg, orientation, 2048, 1000);
    (gyro, acc, acc_cfg)
}

/// Simulated Uhr in Mikrosekunden; `cycles` zählt wie `micros`
/// (`cycles_per_us` = 1).
struct TestClock {
    now_us: Rc<Cell<u32>>,
}

impl Clock for TestClock {
    fn micros(&self) -> u32 {
        self.now_us.get()
    }

    fn millis(&self) -> u32 {
        self.now_us.get() / 1000
    }

    fn cycles(&self) -> u32 {
        self.now_us.get()
    }

    fn cycles_per_us(&self) -> u32 {
        1
    }
}

/// Testhardware unter dem `Fc`: besitzt `App` und `Port` wie `Board` in
/// `bf-fw-stm32`, reicht den wartenden Motorauftrag mit
/// `motor_override` durch und meldet den USB-Zustand über
/// `usb_connected`.
struct TestHw {
    app: App,
    port: Port,
    io: MockSerial,
    usb_connected: bool,
    now_us: Rc<Cell<u32>>,
    #[allow(dead_code)]
    last_motors: [f32; 8],
}

impl FcHw for TestHw {
    fn sample(&mut self) -> Option<Sample> {
        None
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
        None
    }

    fn motors(&mut self, values: &[f32; 8]) {
        self.last_motors = *values;
    }

    fn order(&mut self, _order: &Order) {}

    fn serial(&mut self, view: &FlightView) {
        self.app.flight = view.clone();
        let now_ms = self.now_us.get() / 1000;
        let _ = self.port.process(&mut self.io, &mut self.app, now_ms);
    }

    fn micros(&self) -> u32 {
        self.now_us.get()
    }

    fn millis(&self) -> u32 {
        self.now_us.get() / 1000
    }

    fn dshot_ready(&mut self) -> bool {
        false
    }

    fn motor_override(&mut self) -> Option<MotorOverride> {
        self.app.motor_override.take()
    }

    fn usb_connected(&self) -> bool {
        self.usb_connected
    }
}

/// Prüfstand: `Fc` mit Testhardware, im Scheduler läuft nur der
/// SERIAL-Task (Gyro zweig abgeschaltet).
struct Rig {
    fc: Fc<TestHw>,
    sched: Scheduler<Fc<TestHw>, TASKS>,
    clk: TestClock,
    cfg: Config,
    now_us: Rc<Cell<u32>>,
}

impl Rig {
    fn new(protocol: u8, f3d: bool) -> Self {
        let mut cfg = test_config();
        patch(&mut cfg, protocol, f3d);
        let (gyro, acc, acc_cfg) = make_sensors(&cfg);
        let mut app = App::new();
        patch(&mut app.cfg, protocol, f3d);
        let now_us = Rc::new(Cell::new(0u32));
        let clk = TestClock {
            now_us: now_us.clone(),
        };
        let hw = TestHw {
            app,
            port: Port::new(),
            io: MockSerial::default(),
            usb_connected: true,
            now_us: now_us.clone(),
            last_motors: [0.0; 8],
        };
        let fc = Fc::new(cfg, gyro, acc, acc_cfg, 1, STEP_US, hw);
        let mut sched = Fc::<TestHw>::scheduler(STEP_US as i32);
        sched.init(&clk);
        // Nur SERIAL läuft; der Gyro-Zweig bleibt aus (kein `enable_gyro`).
        sched.set_enabled(id::SERIAL, true);
        let mut rig = Self {
            fc,
            sched,
            clk,
            cfg: test_config(),
            now_us,
        };
        patch(&mut rig.cfg, protocol, f3d);
        rig
    }

    /// Ein Durchgang des SERIAL-Tasks: Zeit um eine Periode vorstellen
    /// und schedulen, bis der Task gelaufen ist.
    fn pass(&mut self) {
        let before = self.sched.task(id::SERIAL).map_or(0, |t| t.run_count);
        self.now_us.set(self.now_us.get().wrapping_add(SERIAL_US));
        for _ in 0..8 {
            self.sched.step(&mut self.fc, &self.clk);
            self.fc.apply(&mut self.sched, &self.clk);
            let after = self.sched.task(id::SERIAL).map_or(0, |t| t.run_count);
            if after != before {
                return;
            }
        }
        panic!("SERIAL-Task lief nicht");
    }

    /// Mehrere Durchgänge (für die 100-ms-Wartezeit des CLI-Eintritts).
    fn passes(&mut self, n: usize) {
        for _ in 0..n {
            self.pass();
        }
    }

    /// Mixer-Ausgabe eines Reglertakts im unscharfen Zustand; `apply_mix`
    /// gibt dann `motor_disarmed` aus.
    fn mixer_output(&mut self) -> [f32; 8] {
        let now_us = self.now_us.get();
        let env = Env {
            now_us,
            now_ms: now_us / 1000,
            rssi_adc: None,
            gyro_calibrating: false,
            acc_calibrating: false,
            dshot_ready: false,
            configurator: false,
        };
        let mut sink = |_o: Order| {};
        *self
            .fc
            .flight
            .pid_step(&self.cfg, &env, [0.0; 3], &mut sink)
    }

    /// Disarm-Wert des Mischers.
    fn disarm(&self) -> f32 {
        self.fc.flight.mixer.rt.ends.disarm
    }
}

/// Setzt vier Motorwerte per `MSP_SET_MOTOR` und lässt einen Durchgang
/// laufen.
fn set_motors(rig: &mut Rig, values: &[u16]) {
    rig.fc
        .hw
        .io
        .feed(&frame(MSP_SET_MOTOR, &u16_payload(values)));
    rig.pass();
}

/// Die Mixer-Ausgabe nach einem `MSP_SET_MOTOR` mit vier Motoren
/// (1000, 1500, 2000 und einer ausserhalb) gegen die Zahlen aus
/// `motorConvertFromExternal`, je für DShot, DShot mit 3D und PWM.
fn check_msp_set_motor(protocol: u8, f3d: bool) {
    let mut rig = Rig::new(protocol, f3d);
    let values = [1000u16, 1500, 2000, 2500];
    set_motors(&mut rig, &values);
    // Antwort ist eine Bestätigung (`$M>`).
    let out = rig.fc.hw.io.take_output();
    assert!(out.starts_with(b"$M>"), "Antwort: {out:?}");
    let output = rig.mixer_output();
    let dshot = is_dshot(protocol);
    for (i, v) in values.iter().enumerate() {
        let expected = from_external(*v, dshot, f3d);
        assert_eq!(
            output[i].to_bits(),
            expected.to_bits(),
            "Motor {i}: {output:?} gegen {expected}"
        );
    }
    // Motoren ab der Motorzahl bleiben auf dem Disarm-Wert.
    let disarm = rig.disarm();
    for (i, v) in output.iter().enumerate().skip(4) {
        assert_eq!(*v, disarm, "Motor {i} nicht auf Disarm");
    }
    // Exakte Sonderfälle der Umrechnung (C: dshot.c:83, pwm_output_hw.c:225).
    if dshot && !f3d {
        assert_eq!(output[0], 0.0, "1000 ist bei DShot der Stop-Befehl");
    }
    if dshot && f3d {
        assert_eq!(output[1], 0.0, "1500 ist bei 3D die Mitte (Stop)");
    }
    if !dshot {
        // PWM reicht den Wert unverändert durch, auch ausserhalb 1000..2000.
        assert_eq!(
            output,
            [1000.0, 1500.0, 2000.0, 2500.0, disarm, disarm, disarm, disarm]
        );
    }
}

#[test]
fn msp_set_motor_dshot() {
    check_msp_set_motor(PROTOCOL_DSHOT600, false);
}

#[test]
fn msp_set_motor_dshot_3d() {
    check_msp_set_motor(PROTOCOL_DSHOT600, true);
}

#[test]
fn msp_set_motor_pwm() {
    check_msp_set_motor(PROTOCOL_PWM, false);
}

/// Zu kurzer Rahmen: Fehlerantwort, nichts gesetzt (C: msp.c:3368).
#[test]
fn msp_set_motor_short_frame_is_error() {
    let mut rig = Rig::new(PROTOCOL_DSHOT600, false);
    // 3 Werte statt der 4 der Motorzahl.
    rig.fc
        .hw
        .io
        .feed(&frame(MSP_SET_MOTOR, &u16_payload(&[1000, 1500, 2000])));
    rig.pass();
    let out = rig.fc.hw.io.take_output();
    assert!(out.starts_with(b"$M!"), "Antwort: {out:?}");
    assert_eq!(rig.fc.hw.app.motor_override, None);
    let disarm = rig.disarm();
    let output = rig.mixer_output();
    assert!(output.iter().all(|&v| v == disarm), "{output:?}");
}

/// Zu langer Rahmen: Bestätigung, die überzähligen Werte wie in C
/// ignoriert (C: msp.c:3367 prueft nur auf zu wenig Daten).
#[test]
fn msp_set_motor_long_frame_ignores_extra() {
    let mut rig = Rig::new(PROTOCOL_DSHOT600, false);
    rig.fc.hw.io.feed(&frame(
        MSP_SET_MOTOR,
        &u16_payload(&[1000, 1500, 2000, 1200, 1800]),
    ));
    rig.pass();
    let out = rig.fc.hw.io.take_output();
    assert!(out.starts_with(b"$M>"), "Antwort: {out:?}");
    let output = rig.mixer_output();
    for (i, v) in [1000u16, 1500, 2000, 1200].iter().enumerate() {
        let expected = dshot_from_external(*v, false);
        assert_eq!(output[i].to_bits(), expected.to_bits(), "Motor {i}");
    }
}

/// CLI-Texte des Befehls `motor` wie `cliMotor` (cli.c:4927), mit PWM
/// (Umrechnung identisch) und 4 Motoren.
#[test]
fn cli_motor_texts() {
    let mut app = App::new();
    patch(&mut app.cfg, PROTOCOL_PWM, false);

    // `motor`: zu wenige Angaben.
    let out = cli(&mut app, "motor");
    assert_eq!(
        out,
        "motor\r\n###ERROR IN motor: INVALID ARGUMENT COUNT###\r\n\r\n# "
    );

    // `motor 0`: nur der Index, kein Wert.
    let out = cli(&mut app, "motor 0");
    assert_eq!(
        out,
        "motor 0\r\nUsing output 0.\r\n###ERROR IN motor: INVALID ARGUMENT COUNT###\r\n\r\n# "
    );

    // `motor 0 1500`: setzt Motor 0 und meldet den umgerechneten Wert.
    let out = cli(&mut app, "motor 0 1500");
    assert_eq!(
        out,
        "motor 0 1500\r\nUsing output 0.\r\nmotor 0: 1500\r\n\r\n# "
    );
    assert_eq!(
        app.motor_override,
        Some(MotorOverride::Set([
            Some(1500),
            None,
            None,
            None,
            None,
            None,
            None,
            None
        ]))
    );

    // `motor 255 1200`: alle Motoren der Motorzahl.
    let out = cli(&mut app, "motor 255 1200");
    assert_eq!(
        out,
        "motor 255 1200\r\nUsing all outputs.\r\nall motors: 1200\r\n\r\n# "
    );
    assert_eq!(
        app.motor_override,
        Some(MotorOverride::Set([
            Some(1200),
            Some(1200),
            Some(1200),
            Some(1200),
            None,
            None,
            None,
            None
        ]))
    );

    // `motor 0 999` und `motor 0 2001`: ausserhalb der Grenzen.
    for line in ["motor 0 999", "motor 0 2001"] {
        let out = cli(&mut app, line);
        assert_eq!(
            out,
            format!(
                "{line}\r\nUsing output 0.\r\n###ERROR IN motor: VALUE NOT BETWEEN 1000 AND 2000###\r\n\r\n# "
            )
        );
    }

    // `motor 9 1500`: Index ausserhalb der Motorzahl.
    let out = cli(&mut app, "motor 9 1500");
    assert_eq!(
        out,
        "motor 9 1500\r\n###ERROR IN motor: INVALID OUTPUT NUMBER. RANGE: 0 - 3.###\r\n\r\n# "
    );

    // `motor 0 1 2`: zu viele Angaben.
    let out = cli(&mut app, "motor 0 1 2");
    assert_eq!(
        out,
        "motor 0 1 2\r\nUsing output 0.\r\n###ERROR IN motor: INVALID ARGUMENT COUNT###\r\n\r\n# "
    );
}

/// Der ausgegebene Wert ist wie in C über `uint32_t` abgeschnitten
/// (cli.c:4964): DShot 1500 ergibt 1046,49… → 1046.
#[test]
fn cli_motor_text_dshot() {
    let mut app = App::new();
    patch(&mut app.cfg, PROTOCOL_DSHOT600, false);
    let out = cli(&mut app, "motor 0 1500");
    assert_eq!(
        out,
        "motor 0 1500\r\nUsing output 0.\r\nmotor 0: 1046\r\n\r\n# "
    );
}

/// Eine Zeile an die interaktive CLI schicken und die ganze Antwort
/// lesen (Echo, Zeilenende, Befehlsausgabe, Prompt); wie `common::cli`.
fn cli(app: &mut App, line: &str) -> String {
    let (mut io, mut port) = (MockSerial::default(), Port::new());
    io.feed(b"#");
    let _ = port.process(&mut io, app, 0);
    let _ = port.process(&mut io, app, 100);
    io.take_output();
    io.feed(line.as_bytes());
    io.feed(b"\n");
    let _ = port.process(&mut io, app, 100);
    String::from_utf8(io.take_output()).unwrap()
}

/// USB verbunden, Motor läuft, getrennt: nach einem Durchgang alles aus
/// (C: tasks.c:181).
#[test]
fn usb_loss_resets_running_motors() {
    let mut rig = Rig::new(PROTOCOL_DSHOT600, false);
    set_motors(&mut rig, &[1500, 1500, 1500, 1500]);
    let disarm = rig.disarm();
    let output = rig.mixer_output();
    assert!(output[..4].iter().all(|&v| v != disarm), "{output:?}");

    rig.fc.hw.usb_connected = false;
    rig.pass();
    let output = rig.mixer_output();
    assert!(output.iter().all(|&v| v == disarm), "{output:?}");
}

/// Ein nach dem Abriss verspäteter `Set`-Auftrag darf die Motoren nicht
/// wieder starten (C: tasks.c:150-155 verwirft die Eingangsdaten).
#[test]
fn late_set_after_loss_stays_off() {
    let mut rig = Rig::new(PROTOCOL_DSHOT600, false);
    set_motors(&mut rig, &[1500, 1500, 1500, 1500]);
    rig.fc.hw.usb_connected = false;
    rig.pass();
    let disarm = rig.disarm();

    // Verspäteter Rahmen bei getrennter Verbindung.
    set_motors(&mut rig, &[1500, 1500, 1500, 1500]);
    let output = rig.mixer_output();
    assert!(output.iter().all(|&v| v == disarm), "{output:?}");
    assert_eq!(rig.fc.hw.app.motor_override, None);
}

/// Scharf getrennt: die Werte bleiben (C: tasks.c:181 prüft
/// `!ARMING_FLAG(ARMED)`); scharf werden sie gespeichert, aber erst
/// unscharf ausgegeben.
#[test]
fn armed_loss_keeps_values() {
    let mut rig = Rig::new(PROTOCOL_DSHOT600, false);
    rig.fc.flight.sh.arming_flags = arming::ARMED;
    set_motors(&mut rig, &[1500, 1500, 1500, 1500]);
    // Scharf gespeichert wie in C (msp.c:3373 kennt keine Scharf-Prüfung).
    let expected = dshot_from_external(1500, false);
    assert_eq!(rig.fc.flight.mixer.motor_disarmed[0], expected);

    rig.fc.hw.usb_connected = false;
    rig.pass();
    assert_eq!(rig.fc.flight.mixer.motor_disarmed[0], expected);
    assert!(rig.fc.flight.mixer.motor_disarmed[..4]
        .iter()
        .all(|&v| v == expected));
}

/// Zweites Mal getrennt nach neuer Verbindung: wieder alles aus
/// (C: `usbWasActive` wird bei jeder Verbindung neu gesetzt).
#[test]
fn second_loss_after_reconnect_resets() {
    let mut rig = Rig::new(PROTOCOL_DSHOT600, false);
    set_motors(&mut rig, &[1500, 1500, 1500, 1500]);
    rig.fc.hw.usb_connected = false;
    rig.pass();
    let disarm = rig.disarm();

    // Neue Verbindung, Motoren wieder setzen.
    rig.fc.hw.usb_connected = true;
    rig.pass();
    set_motors(&mut rig, &[1500, 1500, 1500, 1500]);
    let output = rig.mixer_output();
    assert!(output[..4].iter().all(|&v| v != disarm), "{output:?}");

    // Erneut getrennt.
    rig.fc.hw.usb_connected = false;
    rig.pass();
    let output = rig.mixer_output();
    assert!(output.iter().all(|&v| v == disarm), "{output:?}");
}

/// `exit noreboot` nach laufendem Motor: alles aus (C: cli.c:9141).
#[test]
fn exit_noreboot_resets_motors() {
    exit_resets_motors("exit noreboot");
}

/// `exit` nach laufendem Motor: alles aus (C: cli.c:9141).
#[test]
fn exit_resets_motors_reboot() {
    exit_resets_motors("exit");
}

fn exit_resets_motors(exit_line: &str) {
    let mut rig = Rig::new(PROTOCOL_DSHOT600, false);
    // Interaktive CLI öffnen ('#', erst nach 100 ms).
    rig.fc.hw.io.feed(b"#");
    rig.passes(12);
    rig.fc.hw.io.take_output();

    // Motor über die Befehlszeile setzen; der SERIAL-Durchgang holt den
    // Auftrag im selben Aufruf ab.
    rig.fc.hw.io.feed(b"motor 0 1500\n");
    rig.pass();
    let disarm = rig.disarm();
    let output = rig.mixer_output();
    assert!(output[0] != disarm, "{output:?}");
    assert!(output[1..4].iter().all(|&v| v == disarm), "{output:?}");

    // CLI verlassen: `cliExit` setzt alle Motoren auf Aus.
    rig.fc.hw.io.feed(exit_line.as_bytes());
    rig.fc.hw.io.feed(b"\n");
    rig.pass();
    let output = rig.mixer_output();
    assert!(output.iter().all(|&v| v == disarm), "{output:?}");
}
