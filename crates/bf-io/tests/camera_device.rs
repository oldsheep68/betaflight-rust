// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des RunCam-Device-Protokolls mit dem C-Original (src/main/io/rcdevice.c).
//!
//! Eine nachgebaute Kamera antwortet auf die Fragen des Flugcodes; dieselben
//! Bytes gehen an die C- und die Rust-Seite. Nach jedem Schritt müssen gesendete
//! Bytes, Antworten auf Menütasten, Bereitschaft, Fähigkeiten und Lageanfragen
//! übereinstimmen — ausser bei den C-Fehlern F-088, F-089 und F-090, die der
//! Rust-Code nach Vorgabe korrigiert (dort prüft nur die Rust-Seite).
mod common;

use std::cell::RefCell;
use std::ffi::c_void;

use bf_common::crc::crc8_dvb_s2_update;
use bf_config::gen_pg::RcdeviceConfig;
use bf_config::pg::Config;
use bf_io::camera::device::{feature, Answer, Camera, Outcome};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

use common::{assert_bytes, Pipe};

/// Index der Kameraschnittstelle in C (Kennung 52 = UART2, `id - SERIAL_PORT_USART1`).
const CAM_PORT: i32 = 1;
/// C: serielle Kennung der Kamera (UART2).
const CAM_UART: i8 = 52;

/// Startet C mit einer Kamera an UART2; `change` ändert die Konfiguration.
/// C sucht die Kamera schon beim Boot (rcdeviceInit in src/main/fc/init.c:924).
fn boot_camera(change: impl Fn(&mut Config)) -> (Fc, Config) {
    common::boot_telemetry(1, |cfg| {
        cfg.get_mut::<RcdeviceConfig>().rcdevice_uart = CAM_UART;
        change(cfg);
    })
}

/// Konfiguration wie in C nach `pgResetFn_rcdeviceConfig` (src/main/pg/rcdevice.c:30).
fn test_rcdevice_config() -> RcdeviceConfig {
    RcdeviceConfig {
        initDeviceAttempts: 6,
        _pad1: [0; 3],
        initDeviceAttemptInterval: 1000,
        feature: 0,
        protocolVersion: 0,
        rcdevice_uart: CAM_UART,
        _pad14: [0; 2],
    }
}

// --- Antworten der nachgebauten Kamera -------------------------------------
// Die Prüfsumme über ein vollständiges Paket ist 0, wenn das letzte Byte der
// laufenden Prüfsumme entspricht (C: rcdeviceReceive, src/main/io/rcdevice.c:463).

/// Antwort auf die Geräteinformation: fünf Byte mit Version und Fähigkeiten.
fn info_answer(version: u8, features: u16) -> Vec<u8> {
    let mut a = vec![0xCC, version, features as u8, (features >> 8) as u8];
    let crc = a.iter().fold(0u8, |c, b| crc8_dvb_s2_update(c, &[*b]));
    a.push(crc);
    a
}

/// Antwort auf Druck und Loslassen: zwei Byte (C: expectedResponsesLength).
fn key_answer() -> [u8; 2] {
    [0xCC, crc8_dvb_s2_update(0, &[0xCC])]
}

/// Antwort auf das Öffnen oder Schliessen des Menüs: drei Byte mit Status.
fn connection_answer(status: u8) -> Vec<u8> {
    let mut a = vec![0xCC, status];
    let crc = a.iter().fold(0u8, |c, b| crc8_dvb_s2_update(c, &[*b]));
    a.push(crc);
    a
}

/// C: crc8HighFirst (src/main/io/rcdevice.c:214), für die alte Kamera.
fn crc8_high_first(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x31
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Frage und Antwort der alten Kamera: `55 01 FF crc AA` (src/main/io/rcdevice.c:230).
/// Die Antwort ist gleich aufgebaut wie die Frage.
fn old_question() -> Vec<u8> {
    let mut q = vec![0x55, 0x01, 0xFF, 0xAA];
    let crc = crc8_high_first(&q);
    q[3] = crc;
    q.push(0xAA);
    q
}

/// Lageanfrage der Kamera: `CC 50 crc` (C: rcdeviceReceive, Zustand WAITING_CRC).
fn attitude_request() -> [u8; 3] {
    [0xCC, 0x50, crc8_dvb_s2_update(0, &[0xCC, 0x50])]
}

// --- C-Seite ----------------------------------------------------------------

// Antworten, die der C-Code über den eingebauten Rückruf meldet.
thread_local! {
    static C_ANSWERS: RefCell<Vec<Answer>> = const { RefCell::new(Vec::new()) };
}

/// C: rcdeviceRespParseFunc als eigener Rückruf. Empfängt einen Zeiger auf
/// rcdeviceResponseParseContext_t, dessen erstes Byte der Befehl ist
/// (src/main/io/rcdevice.h:113). Offsets am gebauten Original geprüft:
/// command @0, recvBuf @8, paramData @40, result @120.
extern "C" fn collect_answer(ctx: *const u8) {
    // SAFETY: Zeiger auf rcdeviceResponseParseContext_t aus dem C-Code.
    unsafe {
        let command = *ctx;
        let recv_buf = *(ctx.add(8) as *const *const u8);
        let parameter = *ctx.add(40);
        let result = *ctx.add(120);
        let data = if recv_buf.is_null() {
            0
        } else {
            *recv_buf.add(1)
        };
        let outcome = match result {
            0 => Outcome::Success,
            1 => Outcome::WrongCrc,
            _ => Outcome::Timeout,
        };
        C_ANSWERS.with(|a| {
            a.borrow_mut().push(Answer {
                command,
                parameter,
                outcome,
                data,
            })
        });
    }
}

fn take_c_answers() -> Vec<Answer> {
    C_ANSWERS.with(|a| std::mem::take(&mut *a.borrow_mut()))
}

/// Bereitschaft, Fähigkeiten und Protokollversion in C.
/// Layout von runcamDevice_t am gebauten Original geprüft (kurze Enums):
/// Zeiger @0, buffer[64] @8, protocolVersion (u8) @72, features (u16) @74,
/// isReady (bool) @76 (src/main/io/rcdevice.h:95).
fn c_device(fc: &Fc) -> (bool, u16, u8) {
    let d: [u8; 80] = fc.read("rcdevice_cam.c:runcamDevice");
    (d[76] != 0, u16::from_le_bytes([d[74], d[75]]), d[72])
}

/// Die wartende Anfrage in C, sofern eine offen ist und jetzt nicht abläuft.
/// Layout der Warteschlange am gebauten Original geprüft (queue-relativ):
/// itemCount @2, command @8, timeoutTimestamp @28, protocolVersion @111.
fn c_waiting(fc: &Fc, now_ms: u32) -> Option<(u8, u8)> {
    let q: [u8; 144] = fc.read("waitingResponseQueue");
    if q[2] == 0 {
        return None;
    }
    let ts = u32::from_le_bytes([q[28], q[29], q[30], q[31]]);
    if ts != 0 && now_ms.wrapping_sub(ts) as i32 > 0 {
        return None;
    }
    Some((q[8], q[111]))
}

/// C: runcamDeviceSimulateCameraButton (src/main/io/rcdevice.c:307)
fn c_button(fc: &Fc, operation: u8) -> bool {
    let dev = fc.addr("rcdevice_cam.c:runcamDevice");
    // SAFETY: `bool runcamDeviceSimulateCameraButton(runcamDevice_t *, uint8_t)`
    unsafe {
        fc.func::<extern "C" fn(*mut c_void, u8) -> bool>("runcamDeviceSimulateCameraButton")(
            dev, operation,
        )
    }
}

/// C: runcamDeviceSimulate5KeyOSDCableButtonPress (src/main/io/rcdevice.c:337)
fn c_press(fc: &Fc, operation: u8) {
    let dev = fc.addr("rcdevice_cam.c:runcamDevice");
    // SAFETY: `void runcamDeviceSimulate5KeyOSDCableButtonPress(runcamDevice_t *, uint8_t, rcdeviceRespParseFunc)`
    unsafe {
        fc.func::<extern "C" fn(*mut c_void, u8, extern "C" fn(*const u8))>(
            "runcamDeviceSimulate5KeyOSDCableButtonPress",
        )(dev, operation, collect_answer)
    };
}

/// C: runcamDeviceSimulate5KeyOSDCableButtonRelease (src/main/io/rcdevice.c:347)
fn c_release(fc: &Fc) {
    let dev = fc.addr("rcdevice_cam.c:runcamDevice");
    // SAFETY: `void runcamDeviceSimulate5KeyOSDCableButtonRelease(runcamDevice_t *, rcdeviceRespParseFunc)`
    unsafe {
        fc.func::<extern "C" fn(*mut c_void, extern "C" fn(*const u8))>(
            "runcamDeviceSimulate5KeyOSDCableButtonRelease",
        )(dev, collect_answer)
    };
}

/// C: runcamDeviceOpen5KeyOSDCableConnection und …Close… (src/main/io/rcdevice.c:322, 330)
fn c_connect_menu(fc: &Fc, open: bool) {
    let dev = fc.addr("rcdevice_cam.c:runcamDevice");
    let name = if open {
        "runcamDeviceOpen5KeyOSDCableConnection"
    } else {
        "runcamDeviceClose5KeyOSDCableConnection"
    };
    // SAFETY: `void runcamDevice…5KeyOSDCableConnection(runcamDevice_t *, rcdeviceRespParseFunc)`
    unsafe {
        fc.func::<extern "C" fn(*mut c_void, extern "C" fn(*const u8))>(name)(dev, collect_answer)
    };
}

/// C: runcamDeviceSendAttitude (src/main/io/rcdevice.c:519)
fn c_send_attitude(fc: &Fc) {
    let dev = fc.addr("rcdevice_cam.c:runcamDevice");
    // SAFETY: `void runcamDeviceSendAttitude(runcamDevice_t *)`
    unsafe { fc.func::<extern "C" fn(*mut c_void)>("runcamDeviceSendAttitude")(dev) };
}

/// C: rcdeviceGetRequest (src/main/io/rcdevice.c:383); quittiert die Anfrage.
fn c_take_attitude_request(fc: &Fc) -> bool {
    // SAFETY: `runcamDeviceRequest_t *rcdeviceGetRequest(void)`
    unsafe { !fc.func::<extern "C" fn() -> *const u8>("rcdeviceGetRequest")().is_null() }
}

// --- Beide Seiten nebeneinander ---------------------------------------------

/// Nachweise, dass die interessanten Fälle in den Vergleichen wirklich
/// vorkamen. Ohne sie wäre ein grüner Testlauf wirkungslos.
#[derive(Default, Debug)]
struct Coverage {
    /// Wiederholungen, die ein `receive` gesendet hat
    retries: u32,
    /// Antworten mit Zeitgrenze
    timeouts: u32,
    /// erkannte Lageanfragen
    attitude: u32,
}

/// C- und Rust-Seite mit gleicher Zeit und gleichen Eingangsbytes.
struct Dual {
    fc: Fc,
    rcfg: RcdeviceConfig,
    camera: Camera,
    pipe: Pipe,
    answers: Vec<Answer>,
    now_ms: u32,
    cov: Coverage,
}

impl Dual {
    /// Startet beide Seiten. C hat die Kamera schon beim Boot gesucht; Zeitpunkt
    /// und gesendete Bytes des Starts werden abgelesen und Rust gleich gestartet.
    fn boot(change: impl Fn(&mut Config)) -> Self {
        let (fc, cfg) = boot_camera(change);
        let boot_ms = (fc.time() / 1000) as u32;
        let c_sent = fc.serial_tx(CAM_PORT);
        let rcfg = *cfg.get::<RcdeviceConfig>();
        let mut camera = Camera::new();
        let mut pipe = Pipe::default();
        camera.init(&rcfg, boot_ms, &mut pipe);
        assert_bytes(&pipe.tx, &c_sent, "Start der Kamera-Suche");
        let _ = std::mem::take(&mut pipe.tx);
        Self {
            fc,
            rcfg,
            camera,
            pipe,
            answers: Vec::new(),
            now_ms: boot_ms,
            cov: Coverage::default(),
        }
    }

    /// Stellt die Zeit auf beiden Seiten.
    fn set_time(&mut self, ms: u32) {
        self.now_ms = ms;
        self.fc.set_time(u64::from(ms) * 1000);
    }

    /// Vergleicht die seit dem letzten Vergleich gesendeten Bytes; gibt die
    /// Rust-Bytes zurück.
    fn compare_sent(&mut self, what: &str) -> Vec<u8> {
        let c_sent = self.fc.serial_tx(CAM_PORT);
        let r_sent = std::mem::take(&mut self.pipe.tx);
        assert_bytes(&r_sent, &c_sent, what);
        r_sent
    }

    /// Ein Aufruf von `receive` auf beiden Seiten mit denselben Eingangsbytes.
    /// Vergleicht Gesendetes, Antworten, Bereitschaft, Fähigkeiten und Lageanfragen.
    fn receive(&mut self, rx: &[u8]) {
        self.fc.serial_rx(CAM_PORT, rx);
        self.pipe.rx.extend(rx.iter().copied());
        self.fc.set_time(u64::from(self.now_ms) * 1000);
        // SAFETY: `void rcdeviceReceive(timeUs_t)` (src/main/io/rcdevice.h)
        unsafe { self.fc.func::<extern "C" fn(u32)>("rcdeviceReceive")(self.now_ms * 1000) };
        let c_sent = self.fc.serial_tx(CAM_PORT);
        let mut rust_answers = Vec::new();
        self.camera
            .receive(&self.rcfg, self.now_ms, &mut self.pipe, &mut |a| {
                rust_answers.push(a)
            });
        self.cov.timeouts += rust_answers
            .iter()
            .filter(|a| a.outcome == Outcome::Timeout)
            .count() as u32;
        self.answers.extend(rust_answers);
        let r_sent = std::mem::take(&mut self.pipe.tx);
        if !c_sent.is_empty() {
            self.cov.retries += 1;
        }
        assert_bytes(&r_sent, &c_sent, "gesendete Bytes");
        assert_eq!(self.take_answers(), take_c_answers(), "Antworten");
        let (c_ready, c_features, _) = c_device(&self.fc);
        assert_eq!(self.camera.is_ready(), c_ready, "Bereitschaft");
        assert_eq!(self.camera.features(), c_features, "Fähigkeiten");
        let attitude = self.camera.take_attitude_request();
        assert_eq!(attitude, c_take_attitude_request(&self.fc), "Lageanfrage");
        if attitude {
            self.cov.attitude += 1;
        }
    }

    fn take_answers(&mut self) -> Vec<Answer> {
        std::mem::take(&mut self.answers)
    }

    /// C: runcamDeviceSimulate5KeyOSDCableButtonPress, Rust: `press`.
    fn press(&mut self, operation: u8) {
        self.fc.set_time(u64::from(self.now_ms) * 1000);
        c_press(&self.fc, operation);
        self.camera.press(operation, self.now_ms, &mut self.pipe);
        self.compare_sent("Menütaste Druck");
    }

    /// C: runcamDeviceSimulate5KeyOSDCableButtonRelease, Rust: `release`.
    fn release(&mut self) {
        self.fc.set_time(u64::from(self.now_ms) * 1000);
        c_release(&self.fc);
        self.camera.release(self.now_ms, &mut self.pipe);
        self.compare_sent("Menütaste Loslassen");
    }

    /// C: runcamDeviceOpen/Close5KeyOSDCableConnection, Rust: `connect_menu`.
    fn connect_menu(&mut self, open: bool) {
        self.fc.set_time(u64::from(self.now_ms) * 1000);
        c_connect_menu(&self.fc, open);
        self.camera.connect_menu(open, self.now_ms, &mut self.pipe);
        self.compare_sent("Menü Verbindung");
    }

    /// C: runcamDeviceSimulateCameraButton, Rust: `button`. Gibt die gesendeten
    /// Bytes der Rust-Seite zurück.
    fn button(&mut self, operation: u8) -> Vec<u8> {
        self.fc.set_time(u64::from(self.now_ms) * 1000);
        let c_ret = c_button(&self.fc, operation);
        let r_ret = self.camera.button(operation, &mut self.pipe);
        assert_eq!(r_ret, c_ret, "Rückgabe der Kamera-Taste {operation}");
        self.compare_sent("Kamera-Taste")
    }
}

/// Antwort der nachgebauten Kamera auf die offene Anfrage in C, wenn sie jetzt
/// nicht abläuft. Ohne falsche Prüfsummen und ohne unbekannte Befehle, damit
/// F-089 und F-090 im Zufallstest nicht auslösen.
fn waiting_answer(fc: &Fc, now_ms: u32, rng: &mut Rng) -> Option<Vec<u8>> {
    let (command, protocol) = c_waiting(fc, now_ms)?;
    match (command, protocol) {
        (0x00, 1) => {
            let version = (rng.next_u32() % 3) as u8;
            let features = (rng.next_u32() & 0xFFFF) as u16;
            Some(info_answer(version, features))
        }
        (0x02 | 0x03, 1) => Some(key_answer().to_vec()),
        (0x04, 1) => Some(connection_answer(rng.next_u32() as u8)),
        // Die Suche nach der alten Kamera (F-088) darf hier nicht vorkommen.
        _ => None,
    }
}

// --- Tests ------------------------------------------------------------------

/// Kamera antwortet richtig: Bereitschaft und Fähigkeiten, danach Tasten mit
/// Protokoll 1. Die Antwort kommt in Stücken von einem Byte und mit Müll davor.
#[test]
fn camera_answers_correctly() {
    let mut d = Dual::boot(|_| {});
    // Müll vor der Antwort (kein Kopfbyte 0xCC)
    d.receive(&[0x00, 0x11, 0x55, 0xAA]);
    for &b in &info_answer(1, 0x0207) {
        d.set_time(d.now_ms + 10);
        d.receive(&[b]);
    }
    assert!(d.camera.is_ready());
    assert_eq!(d.camera.features(), 0x0207);
    assert_eq!(c_device(&d.fc).2, 1, "Protokoll 1 in C");
    // Menütasten mit Protokoll 1, jede richtig beantwortet
    d.press(3);
    d.receive(&key_answer());
    d.release();
    d.receive(&key_answer());
    d.connect_menu(true);
    d.receive(&connection_answer(0x01));
    d.connect_menu(false);
    d.receive(&connection_answer(0x01));
    // 0 sendet nichts (C: RCDEVICE_PROTOCOL_5KEY_SIMULATION_NONE)
    d.press(0);
    // Kamera-Taste mit Protokoll 1
    d.button(2);
}

/// Keine Antwort: Der Zeitpunkt jeder Wiederholung stimmt auf die Millisekunde
/// mit C überein. Ab dem Ende der Suche weicht C ab (F-088), ab dort prüft nur
/// noch die Rust-Seite.
#[test]
fn no_answer_retries_like_c() {
    let mut d = Dual::boot(|_| {});
    let start = d.now_ms;
    // Suche nach Protokoll 1: jede Millisekunde gegen C prüfen. Abgelaufen ist
    // eine Anfrage bei `jetzt > Zeitpunkt`, darum driftet der Zeitpunkt je
    // Wiederholung um eine Millisekunde.
    for now in start + 1..=start + 7007 {
        d.set_time(now);
        d.receive(&[]);
    }
    // Ab dem Ende der Suche nur noch Rust prüfen (F-088): die alte Kamera wird
    // mit den Wiederholungen und dem Abstand aus der Konfiguration gefragt.
    let question = old_question();
    let mut retries = 0;
    for now in start + 7008..=start + 14_600 {
        let mut answers = Vec::new();
        d.camera
            .receive(&d.rcfg, now, &mut d.pipe, &mut |a| answers.push(a));
        assert!(answers.is_empty(), "keine Menütaste in der Suche");
        let tx = std::mem::take(&mut d.pipe.tx);
        if tx == question {
            retries += 1;
        } else {
            assert!(tx.is_empty(), "unerwartet bei {now}: {tx:02x?}");
        }
        assert!(
            !d.camera.is_ready(),
            "alte Kamera ohne Antwort nicht bereit"
        );
    }
    assert_eq!(retries, 6, "Wiederholungen der Suche nach der alten Kamera");
}

/// Protokoll 0, 1 und 2 aus der Konfiguration: `button` für die Tasten 0 bis 4.
#[test]
fn button_protocols_from_config() {
    for protocol in [0u8, 1, 2] {
        let mut d = Dual::boot(|cfg| {
            cfg.get_mut::<RcdeviceConfig>().protocolVersion = protocol;
        });
        for operation in 0..=4u8 {
            let sent = d.button(operation);
            match protocol {
                0 => {
                    // Altes Format: 55 01 (Taste+1) crc AA
                    let mut expected = vec![0x55, 0x01, operation.wrapping_add(1), 0xAA];
                    let crc = crc8_high_first(&expected);
                    expected[3] = crc;
                    expected.push(0xAA);
                    assert_eq!(sent, expected, "Protokoll 0, Taste {operation}");
                }
                1 => {
                    // Protokoll 1: CC 01 Taste crc
                    assert_eq!(sent[..3], [0xCC, 0x01, operation], "Protokoll 1");
                    assert_eq!(
                        crc8_dvb_s2_update(0, &sent),
                        0,
                        "Prüfsumme über das ganze Paket"
                    );
                }
                _ => assert!(sent.is_empty(), "Protokoll 2 sendet nichts"),
            }
        }
    }
}

/// 300 zufällige Abläufe zu 60 Schritten ohne falsche Prüfsummen und ohne
/// unbekannte Befehle: Tasten, richtige Antworten, Lageanfragen und Pausen von
/// 0 bis 1500 ms. Nach jedem Schritt sind gesendete Bytes und Antworten gleich.
#[test]
fn random_flows_match_c() {
    let mut rng = Rng::new(0x5EED);
    let mut cov = Coverage::default();
    let mut actions = [0u32; 6];
    for flow in 0..300 {
        let mut d = Dual::boot(|_| {});
        // Die Suche sofort richtig beantworten, damit F-088 nicht auslöst.
        let version = (rng.next_u32() % 3) as u8;
        let features = (rng.next_u32() & 0xFFFF) as u16;
        d.receive(&info_answer(version, features));
        assert!(d.camera.is_ready(), "Ablauf {flow}: Kamera bereit");
        for step in 0..60 {
            let pause = rng.next_u32() % 1501;
            d.set_time(d.now_ms + pause);
            let mut rx = Vec::new();
            let arm = (rng.next_u32() % 6) as usize;
            actions[arm] += 1;
            match arm {
                0 => d.press((rng.next_u32() % 6) as u8),
                1 => d.release(),
                2 => d.connect_menu(rng.next_u32().is_multiple_of(2)),
                3 => {
                    let _ = d.button(rng.next_u32() as u8);
                }
                4 => {
                    // Kamera antwortet auf die offene Anfrage, wenn sie nicht abläuft
                    if let Some(answer) = waiting_answer(&d.fc, d.now_ms, &mut rng) {
                        rx = answer;
                    }
                }
                _ => {
                    // Lageanfrage der Kamera, wenn keine Anfrage offen ist
                    if c_waiting(&d.fc, d.now_ms).is_none() {
                        rx = attitude_request().to_vec();
                    }
                }
            }
            d.receive(&rx);
            assert!(
                d.camera.is_ready(),
                "Ablauf {flow} Schritt {step}: Bereitschaft verloren"
            );
        }
        cov.retries += d.cov.retries;
        cov.timeouts += d.cov.timeouts;
        cov.attitude += d.cov.attitude;
    }
    // Nachweise, dass die interessanten Fälle wirklich vorkamen
    assert!(
        actions[..4].iter().all(|&n| n > 0),
        "jede Tastenart: {actions:?}"
    );
    assert!(actions[4] > 0, "Antworten der Kamera: {actions:?}");
    assert!(cov.retries > 0, "Wiederholungen");
    assert!(cov.timeouts > 0, "Zeitgrenzen: {cov:?}");
    assert!(cov.attitude > 0, "Lageanfragen");
}

/// F-088: Die alte Kamera antwortet auf die erste und auf die letzte
/// Wiederholung und ist danach bereit; `button` sendet das alte Format.
#[test]
fn f088_old_camera_answers_on_first_and_last_retry() {
    let question = old_question();
    // Nach wie vielen gesendeten Fragen der alten Suche geantwortet wird:
    // 2 = erste Wiederholung, 7 = letzte Wiederholung (1 Frage + 6 Wiederholungen).
    for (label, answer_after) in [("erste Wiederholung", 2u32), ("letzte Wiederholung", 7)] {
        let cfg = test_rcdevice_config();
        let mut camera = Camera::new();
        let mut pipe = Pipe::default();
        camera.init(&cfg, 0, &mut pipe);
        let mut start = vec![0xCC, 0x00];
        let crc = start.iter().fold(0u8, |c, b| crc8_dvb_s2_update(c, &[*b]));
        start.push(crc);
        assert_eq!(std::mem::take(&mut pipe.tx), start, "Start der Suche");
        let mut old_sends = 0u32;
        let mut now = 0u32;
        while now < 20_000 && !camera.is_ready() {
            now += 1;
            if old_sends == answer_after {
                // Die Antwort der alten Kamera ist gleich aufgebaut wie die Frage.
                pipe.rx.extend(question.iter().copied());
                old_sends = u32::MAX; // nur einmal antworten
            }
            let mut answers = Vec::new();
            camera.receive(&cfg, now, &mut pipe, &mut |a| answers.push(a));
            assert!(answers.is_empty(), "keine Menütaste in der Suche");
            let tx = std::mem::take(&mut pipe.tx);
            if tx == question {
                old_sends += 1;
            }
        }
        assert!(camera.is_ready(), "{label}: alte Kamera bereit");
        assert_eq!(
            camera.features(),
            feature::POWER_BUTTON | feature::WIFI_BUTTON | feature::CHANGE_MODE,
            "{label}: die drei ersten Fähigkeiten"
        );
        // button sendet das alte Format (Protokoll 0)
        for operation in 0..=4u8 {
            let mut expected = vec![0x55, 0x01, operation.wrapping_add(1), 0xAA];
            let crc = crc8_high_first(&expected);
            expected[3] = crc;
            expected.push(0xAA);
            assert!(
                camera.button(operation, &mut pipe),
                "{label}: Taste {operation}"
            );
            assert_eq!(
                std::mem::take(&mut pipe.tx),
                expected,
                "{label}: altes Format für Taste {operation}"
            );
        }
    }
}

/// F-089: Nach einer falschen Prüfsumme beginnt der Empfang neu. 300 Bytes
/// danach und dann die richtige Antwort: angenommen.
#[test]
fn f089_wrong_crc_restarts_reception() {
    let cfg = test_rcdevice_config();
    // Müll ohne Kopfbyte 0xCC
    let garbage: Vec<u8> = (0..300).map(|i| (i % 200) as u8).collect();
    // a) Suche nach der Kamera: falsche Prüfsumme, Müll, dann richtige Antwort
    let mut camera = Camera::new();
    let mut pipe = Pipe::default();
    camera.init(&cfg, 0, &mut pipe);
    let _ = std::mem::take(&mut pipe.tx);
    let mut rx = vec![0xCC, 0x01, 0x07, 0x02, 0x00]; // falsche Prüfsumme
    rx.extend(&garbage);
    rx.extend(info_answer(1, 0x0207));
    pipe.rx.extend(rx.iter().copied());
    let mut answers = Vec::new();
    camera.receive(&cfg, 100, &mut pipe, &mut |a| answers.push(a));
    assert!(answers.is_empty(), "die Suche meldet nicht über on_answer");
    assert!(
        pipe.tx.is_empty(),
        "bei falscher Prüfsumme folgt nichts (C schickt dort einmal die alte Frage)"
    );
    assert!(camera.is_ready(), "richtige Antwort nach Müll angenommen");
    assert_eq!(camera.features(), 0x0207);
    // b) Menütaste: on_answer mit WrongCrc, dann mit Success
    let mut camera = Camera::new();
    let mut pipe = Pipe::default();
    camera.init(&cfg, 0, &mut pipe);
    let _ = std::mem::take(&mut pipe.tx);
    // Erst die Suche richtig beantworten, damit die Menütaste Platz hat
    pipe.rx.extend(info_answer(1, 0x0207));
    camera.receive(&cfg, 10, &mut pipe, &mut |_| {});
    assert!(camera.is_ready());
    let _ = std::mem::take(&mut pipe.tx);
    camera.press(3, 100, &mut pipe);
    let _ = std::mem::take(&mut pipe.tx);
    let mut rx = vec![0xCC, 0x00]; // falsche Prüfsumme (rest 0x60)
    rx.extend(&garbage);
    rx.extend(key_answer());
    pipe.rx.extend(rx.iter().copied());
    let mut answers = Vec::new();
    camera.receive(&cfg, 200, &mut pipe, &mut |a| answers.push(a));
    assert_eq!(
        answers,
        [
            Answer {
                command: 0x02,
                parameter: 3,
                outcome: Outcome::WrongCrc,
                data: 0x00,
            },
            Answer {
                command: 0x02,
                parameter: 3,
                outcome: Outcome::Success,
                data: key_answer()[1],
            },
        ],
        "WrongCrc und danach Success"
    );
}

/// F-090: Nach einem unbekannten Befehl wartet der Empfänger wieder auf das
/// Kopfbyte. Die Lageanfrage danach wird sofort und nach 300 ms erkannt.
#[test]
fn f090_attitude_after_unknown_command() {
    let cfg = test_rcdevice_config();
    let mut camera = Camera::new();
    let mut pipe = Pipe::default();
    camera.init(&cfg, 0, &mut pipe);
    // Suche und Suche nach der alten Kamera zu Ende laufen lassen, damit
    // keine Anfrage offen ist (sonst liest der Empfänger die Anfragen als Antwort).
    for now in 1..=15_000 {
        camera.receive(&cfg, now, &mut pipe, &mut |_| {});
        let _ = std::mem::take(&mut pipe.tx);
    }
    assert!(!camera.is_ready());
    let request = attitude_request();
    // Unbekannter Befehl allein erkennt nichts
    pipe.rx.extend([0xCC, 0x10, 0x00]);
    camera.receive(&cfg, 15_001, &mut pipe, &mut |_| {});
    assert!(!camera.take_attitude_request(), "unbekannter Befehl");
    // Lageanfrage sofort danach
    pipe.rx.extend(request);
    camera.receive(&cfg, 15_001, &mut pipe, &mut |_| {});
    assert!(camera.take_attitude_request(), "sofort erkannt");
    // und nach 300 ms
    pipe.rx.extend(request);
    camera.receive(&cfg, 15_301, &mut pipe, &mut |_| {});
    assert!(camera.take_attitude_request(), "nach 300 ms erkannt");
    // 200 ms Pause mitten im Paket: danach wartet der Empfänger auf das Kopfbyte
    pipe.rx.extend([0xCC, 0x50]);
    camera.receive(&cfg, 15_400, &mut pipe, &mut |_| {});
    assert!(
        !camera.take_attitude_request(),
        "Paket noch nicht vollständig"
    );
    pipe.rx.extend([request[2]]);
    camera.receive(&cfg, 15_700, &mut pipe, &mut |_| {});
    assert!(
        !camera.take_attitude_request(),
        "nach der Pause zählt das letzte Byte nicht mehr zum Paket"
    );
    pipe.rx.extend(request);
    camera.receive(&cfg, 15_800, &mut pipe, &mut |_| {});
    assert!(camera.take_attitude_request(), "danach wieder erkannt");
}

/// `send_attitude`: 1000 zufällige Lagen gegen C. In C steht die Lage in
/// `attitude` (drei i16, Zehntelgrad).
#[test]
fn send_attitude_matches_c() {
    let mut d = Dual::boot(|_| {});
    let mut rng = Rng::new(99);
    for _ in 0..1000 {
        let roll = rng.next_u32() as u16 as i16;
        let pitch = rng.next_u32() as u16 as i16;
        let yaw = rng.next_u32() as u16 as i16;
        d.fc.write("attitude", [roll, pitch, yaw]);
        c_send_attitude(&d.fc);
        let c_sent = d.fc.serial_tx(CAM_PORT);
        d.camera.send_attitude(roll, pitch, yaw, &mut d.pipe);
        let r_sent = std::mem::take(&mut d.pipe.tx);
        assert_bytes(&r_sent, &c_sent, "Lage");
        // CC 50, drei uint16 little-endian, Prüfsumme über das ganze Paket
        assert_eq!(r_sent[..2], [0xCC, 0x50]);
        assert_eq!(r_sent.len(), 9);
        assert_eq!(crc8_dvb_s2_update(0, &r_sent), 0);
    }
}
