// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_io::range::hardware;
use bf_io::range::lidar_tf::LidarTf;
use bf_io::range::DeviceInfo;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{assert_bytes, Pipe, PORT, UART};

/// C-Funktionen und -Variablen des Treibers. Die statischen brauchen den Dateinamen
/// dazu; `lidarTFDetect` ist global und eindeutig, der blanke Name genügt.
const UPDATE: &str = "rangefinder_lidartf.c:lidarTFUpdate";
const READ: &str = "rangefinder_lidartf.c:lidarTFGetDistance";
const ERRORS: &str = "rangefinder_lidartf.c:lidarTFerrors";
const PROCESS_FRAME: &str = "rangefinder_lidartf.c:tfProcessFrame";
const DETECT: &str = "lidarTFDetect";

/// C: `TF_FRAME_SYNC_BYTE` (rangefinder_lidartf.c:54)
const SYNC: u8 = 0x59;

/// Die ersten Felder von `rangefinderDev_t` (drivers/rangefinder/rangefinder.h:36-41).
#[repr(C)]
#[derive(Clone, Copy)]
struct DevFields {
    delay_ms: u32,
    max_range_cm: i16,
    cone: i16,
    cone_extended: i16,
}

/// Startet C mit Abstandssensor `hw` an [`UART`] und liefert die Startbytes.
/// Wie `boot_lidar` in c_side.rs (crates/bf-io/tests/c_side.rs:775).
fn boot_lidar(hw: u8) -> (Fc, Vec<u8>) {
    let mut cfg = bf_oracle_fc::flight::test_config();
    let range = cfg.get_mut::<bf_config::gen_pg::RangefinderConfig>();
    range.rangefinder_hardware = hw;
    range.rangefinder_uart = UART;
    let fc = Fc::full();
    fc.boot(&cfg);
    assert!(
        fc.uart_settings(PORT).is_some(),
        "C hat UART3 nicht geöffnet"
    );
    let sent = fc.serial_tx(PORT);
    (fc, sent)
}

/// Bootet beide Seiten mit Sensor `hw` und vergleicht die Startbytes.
fn boot_both(hw: u8) -> (Fc, LidarTf, Pipe) {
    let (fc, sent) = boot_lidar(hw);
    let mut port = Pipe::default();
    let sensor = LidarTf::new(hw, &mut port).expect("TF-Sensor");
    assert_bytes(&port.tx, &sent, &format!("Startbytes Sensor {hw}"));
    port.tx.clear();
    (fc, sensor, port)
}

/// Ein Durchlauf in C: Bytes ankommen lassen, auswerten, Messwert abholen.
/// Wie `lidar_step` in c_side.rs (crates/bf-io/tests/c_side.rs:791).
fn lidar_step(fc: &Fc, now_ms: u32, rx: &[u8]) -> (i32, Vec<u8>) {
    fc.set_time(u64::from(now_ms) * 1000);
    if !rx.is_empty() {
        assert!(fc.serial_rx(PORT, rx));
    }
    // SAFETY: Beide Funktionen nehmen einen Zeiger, den sie nicht benutzen (UNUSED(dev)).
    let value = unsafe {
        fc.func::<extern "C" fn(*mut std::ffi::c_void)>(UPDATE)(std::ptr::null_mut());
        fc.func::<extern "C" fn(*mut std::ffi::c_void) -> i32>(READ)(std::ptr::null_mut())
    };
    (value, fc.serial_tx(PORT))
}

/// C: Fehlerzähler `lidarTFerrors` (rangefinder_lidartf.c:136).
fn c_errors(fc: &Fc) -> u32 {
    fc.read(ERRORS)
}

/// Ein Schritt auf beiden Seiten zur gleichen Zeit mit denselben Bytes:
/// Messwert, Fehlerzähler und gesendete Bytes müssen übereinstimmen.
fn compare_step(
    fc: &Fc,
    sensor: &mut LidarTf,
    port: &mut Pipe,
    now_ms: u32,
    rx: &[u8],
    what: &str,
) {
    let (c_value, c_sent) = lidar_step(fc, now_ms, rx);
    let c_err = c_errors(fc);
    port.rx.extend(rx.iter().copied());
    sensor.update(now_ms, port);
    assert_eq!(sensor.distance(), c_value, "{what}: Messwert");
    assert_eq!(sensor.errors(), c_err, "{what}: Fehlerzähler");
    let r_sent = std::mem::take(&mut port.tx);
    assert_bytes(&r_sent, &c_sent, what);
}

/// Nutzbytes eines Rahmens: Abstand und Signalstärke little-endian, dann Byte 4 und 5.
/// C: Rahmenformate in rangefinder_lidartf.c:58-112.
fn payload(distance: u16, strength: u16, byte4: u8, byte5: u8) -> [u8; 6] {
    let d = distance.to_le_bytes();
    let s = strength.to_le_bytes();
    [d[0], d[1], s[0], s[1], byte4, byte5]
}

/// Rahmen auf der Leitung: zwei Sync-Bytes, Nutzbytes, Prüfsumme über alle bisherigen
/// Bytes. C: `lidarTFUpdate` (rangefinder_lidartf.c:248-251).
fn wire_frame(payload: [u8; 6]) -> [u8; 9] {
    let mut frame = [0u8; 9];
    frame[0] = SYNC;
    frame[1] = SYNC;
    frame[2..8].copy_from_slice(&payload);
    frame[8] = frame[..8].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    frame
}

/// Zufällige Nutzbytes; der Abstand liegt abwechselnd dicht um die Messbereiche
/// (0 bis 2600) und über dem ganzen u16-Bereich.
fn random_payload(rng: &mut Rng) -> [u8; 6] {
    let distance = if rng.next_u32().is_multiple_of(2) {
        (rng.next_u32() % 2601) as u16
    } else {
        rng.next_u32() as u16
    };
    payload(
        distance,
        rng.next_u32() as u16,
        rng.next_u32() as u8,
        rng.next_u32() as u8,
    )
}

/// Die Angaben, die `lidarTFDetect` in C am Gerät setzt (rangefinder_lidartf.c:302-306):
/// `delayMs` = `TF_TASK_PERIOD_MS`, `maxRangeCm` = `rangeMax`, beide Winkel 900.
fn expected_info(hw: u8) -> DeviceInfo {
    let max_range_cm = match hw {
        hardware::TFMINI => 1200,
        hardware::TF02 => 2200,
        hardware::TFNOVA => 1400,
        _ => unreachable!("kein TF-Sensor"),
    };
    DeviceInfo {
        delay_ms: 10,
        max_range_cm,
        cone: 900,
        cone_extended: 900,
    }
}

/// Dieselben Felder in C nach dem Boot, aus `rangefinder` (sensors/rangefinder.c:71);
/// die Variable ist global und eindeutig, der blanke Name genügt.
fn c_dev_info(fc: &Fc) -> DeviceInfo {
    let dev: DevFields = fc.read("rangefinder");
    DeviceInfo {
        delay_ms: dev.delay_ms,
        max_range_cm: dev.max_range_cm,
        cone: dev.cone,
        cone_extended: dev.cone_extended,
    }
}

/// Nummern 0 bis 20: nur 2, 3 und 8 sind TF-Sensoren. Startbytes und Geräte-Angaben
/// stimmen mit C überein, alle anderen Nummern liefern `None` wie C `false`.
#[test]
fn detect() {
    let (fc, _) = boot_lidar(hardware::TFMINI);
    // SAFETY: Signatur aus rangefinder_lidartf.c:285; der Typ ist ein Byte
    // (-fshort-enums). Aufgerufen wird der Zeiger nur mit Nicht-TF-Typen: `findInfo`
    // bricht ab, bevor `dev` oder der Port berührt werden (:287-290).
    let c_detect = unsafe { fc.func::<extern "C" fn(*mut std::ffi::c_void, u8) -> bool>(DETECT) };
    for hw in 0..=20u8 {
        if matches!(hw, hardware::TFMINI | hardware::TF02 | hardware::TFNOVA) {
            continue;
        }
        let mut port = Pipe::default();
        assert!(
            LidarTf::new(hw, &mut port).is_none(),
            "Rust hält {hw} für einen TF-Sensor"
        );
        assert!(port.tx.is_empty(), "Rust sendet bei {hw} Bytes");
        assert!(
            !c_detect(std::ptr::null_mut(), hw),
            "C hält {hw} für einen TF-Sensor"
        );
    }
    for hw in [hardware::TFMINI, hardware::TF02, hardware::TFNOVA] {
        let (fc, sensor, _port) = boot_both(hw);
        assert_eq!(sensor.info(), expected_info(hw), "Angaben Sensor {hw}");
        assert_eq!(
            sensor.info(),
            c_dev_info(&fc),
            "Angaben Sensor {hw} gegen C"
        );
    }
}

/// Abstände an den Grenzen mit Byte 4 und Byte 5 je 0 bis 255: Rust über die
/// Schnittstelle, C über dieselbe Rahmenauswertung `tfProcessFrame`.
#[test]
fn distance_matrix() {
    const DISTANCES: [u16; 12] = [0, 9, 10, 39, 40, 1200, 1201, 1400, 1401, 2200, 2201, 65535];
    for hw in [hardware::TFMINI, hardware::TF02, hardware::TFNOVA] {
        let (fc, mut sensor, mut port) = boot_both(hw);
        // SAFETY: Signatur aus rangefinder_lidartf.c:172. `devInfo` steht seit dem
        // Boot auf diesem Sensor; jeder Aufruf des Zeigers zeigt auf 6 lesbare Bytes.
        let c_process = unsafe { fc.func::<extern "C" fn(*const u8, i32) -> i32>(PROCESS_FRAME) };
        for &distance in &DISTANCES {
            for byte4 in 0..=u8::MAX {
                for byte5 in 0..=u8::MAX {
                    let p = payload(distance, 50, byte4, byte5);
                    let c = c_process(p.as_ptr(), 6);
                    port.rx.extend(wire_frame(p).iter().copied());
                    sensor.update(1000, &mut port);
                    assert_eq!(
                        sensor.distance(),
                        c,
                        "Sensor {hw}, Abstand {distance}, Byte 4 {byte4}, Byte 5 {byte5}"
                    );
                }
            }
        }
        assert_eq!(sensor.errors(), 0, "Sensor {hw}: alle Prüfsummen gültig");
        assert!(
            port.tx.is_empty(),
            "Sensor {hw}: keine Neueinstellung während der Rahmenflut"
        );
    }
}

/// Falsche Prüfsumme: der Messwert bleibt stehen, der Fehlerzähler steigt — auf
/// beiden Seiten gleich. Der gültige Rahmen vorher entspricht `lidar_tf_answers`
/// in c_side.rs (crates/bf-io/tests/c_side.rs:805).
#[test]
fn wrong_checksum() {
    for hw in [hardware::TFMINI, hardware::TF02, hardware::TFNOVA] {
        let (fc, mut sensor, mut port) = boot_both(hw);
        let start = (fc.time() / 1000) as u32;
        // Abstand 100, Byte 4 = 7, Byte 5 = 100: für alle drei Sensoren gültig,
        // beim TFmini wegen Integralzeit 7 um 13 kürzer (rangefinder_lidartf.c:190-193).
        let expected = if hw == hardware::TFMINI { 87 } else { 100 };
        let good = wire_frame(payload(100, 50, 7, 100));
        compare_step(
            &fc,
            &mut sensor,
            &mut port,
            start + 1,
            &good,
            "gültiger Rahmen",
        );
        assert_eq!(
            sensor.distance(),
            expected,
            "Sensor {hw} nach gültigem Rahmen"
        );
        // Falsche Prüfsumme: Messwert bleibt, Fehler zählt.
        let mut bad = good;
        bad[8] = bad[8].wrapping_add(1);
        compare_step(
            &fc,
            &mut sensor,
            &mut port,
            start + 2,
            &bad,
            "falsche Prüfsumme",
        );
        assert_eq!(sensor.distance(), expected, "Sensor {hw}: Messwert bleibt");
        assert_eq!(sensor.errors(), 1, "Sensor {hw}: ein Fehler");
        compare_step(
            &fc,
            &mut sensor,
            &mut port,
            start + 3,
            &bad,
            "zweite falsche Prüfsumme",
        );
        assert_eq!(sensor.errors(), 2, "Sensor {hw}: zwei Fehler");
        assert_eq!(sensor.distance(), expected, "Sensor {hw}: Messwert bleibt");
    }
}

/// Rahmen in Stücken von 1 bis 9 Bytes, mit Müll und einzelnen Sync-Bytes davor.
/// Ein einzelnes Sync-Byte direkt vor dem ersten Rahmen verlagert dessen Beginn;
/// beide Seiten müssen denselben Rahmenverlust und Zählerstand zeigen.
#[test]
fn fragmented_frames() {
    let mut rng = Rng::new(3);
    for hw in [hardware::TFMINI, hardware::TF02, hardware::TFNOVA] {
        for chunk in 1..=9usize {
            let (fc, mut sensor, mut port) = boot_both(hw);
            let start = (fc.time() / 1000) as u32;
            let mut stream = Vec::new();
            for _ in 0..3 {
                // Müll ohne Sync-Byte, dann ein einzelnes Sync-Byte
                for _ in 0..(1 + rng.next_u32() % 4) {
                    stream.push((rng.next_u32() as u8) % SYNC);
                }
                stream.push(SYNC);
            }
            // Ein einzelnes Sync-Byte direkt vor dem ersten Rahmen
            stream.push(SYNC);
            stream.extend(wire_frame(payload(100, 50, 7, 100)).iter().copied());
            for _ in 0..(1 + rng.next_u32() % 4) {
                stream.push((rng.next_u32() as u8) % SYNC);
            }
            stream.extend(wire_frame(payload(500, 60, 8, 95)).iter().copied());
            // Stückweise an beide Seiten; die Zeit schreitet je Stück um 10 ms fort.
            let mut now = start;
            for (i, piece) in stream.chunks(chunk).enumerate() {
                now = now.wrapping_add(10);
                let what = format!("Sensor {hw}, Stücklänge {chunk}, Teil {i}");
                compare_step(&fc, &mut sensor, &mut port, now, piece, &what);
            }
            // Der zweite Rahmen kommt unverstümmelt an (Abstand 500); der verlagert
            // begonnene erste Rahmen scheitert an der Prüfsumme (ein Fehler).
            assert_eq!(
                sensor.distance(),
                500,
                "Sensor {hw}, Stücklänge {chunk}: Messwert"
            );
            assert_eq!(
                sensor.errors(),
                1,
                "Sensor {hw}, Stücklänge {chunk}: Fehlerzähler"
            );
        }
    }
}

/// Ausfall: über 3 s in Schritten von 10 ms müssen die Zeitpunkte der Neueinstellung
/// auf beiden Seiten gleich sein.
#[test]
fn reconf_on_timeout() {
    for hw in [hardware::TFMINI, hardware::TF02, hardware::TFNOVA] {
        let (fc, mut sensor, mut port) = boot_both(hw);
        let start = (fc.time() / 1000) as u32;
        let mut c_times = Vec::new();
        let mut r_times = Vec::new();
        for k in 0..=300u32 {
            let now = start + k * 10;
            let what = format!("Sensor {hw}, Schritt {k}");
            let (c_value, c_sent) = lidar_step(&fc, now, &[]);
            if !c_sent.is_empty() {
                c_times.push(now);
            }
            sensor.update(now, &mut port);
            let r_sent = std::mem::take(&mut port.tx);
            if !r_sent.is_empty() {
                r_times.push(now);
            }
            assert_eq!(sensor.distance(), c_value, "{what}: Messwert");
            assert_eq!(sensor.errors(), c_errors(&fc), "{what}: Fehlerzähler");
            assert_bytes(&r_sent, &c_sent, &what);
        }
        if hw == hardware::TFNOVA {
            // C sendet bei der Neueinstellung für den TFnova nichts
            // (rangefinder_lidartf.c:159-160); der Zeitpunkt ist von aussen nicht
            // sichtbar — beide Seiten bleiben still.
            assert!(c_times.is_empty() && r_times.is_empty());
        } else {
            assert!(
                !c_times.is_empty(),
                "Sensor {hw}: keine Neueinstellung beobachtet"
            );
            assert_eq!(
                r_times, c_times,
                "Sensor {hw}: Zeitpunkte der Neueinstellung"
            );
        }
    }
}

/// 300 zufällige Abläufe je Sensor zu 100 Schritten aus richtigen, falschen und
/// abgeschnittenen Rahmen und Pausen von 0 bis 600 ms.
#[test]
fn random_runs() {
    let mut rng = Rng::new(1);
    for hw in [hardware::TFMINI, hardware::TF02, hardware::TFNOVA] {
        for run in 0..300 {
            let (fc, mut sensor, mut port) = boot_both(hw);
            let mut now = (fc.time() / 1000) as u32;
            for i in 0..100 {
                // Pause von 0 bis 600 ms
                now = now.wrapping_add(rng.next_u32() % 601);
                let bytes: Vec<u8> = match rng.next_u32() % 4 {
                    // richtiger Rahmen
                    0 => wire_frame(random_payload(&mut rng)).to_vec(),
                    // falscher Rahmen: Prüfsumme garantiert verkehrt
                    1 => {
                        let mut f = wire_frame(random_payload(&mut rng));
                        f[8] = f[8].wrapping_add(1 + (rng.next_u32() % 255) as u8);
                        f.to_vec()
                    }
                    // abgeschnittener Rahmen: 1 bis 8 der 9 Bytes
                    2 => {
                        let f = wire_frame(random_payload(&mut rng));
                        let keep = 1 + (rng.next_u32() % 8) as usize;
                        f[..keep].to_vec()
                    }
                    // Pause ohne Bytes
                    _ => Vec::new(),
                };
                let what = format!("Sensor {hw}, Ablauf {run}, Schritt {i}");
                compare_step(&fc, &mut sensor, &mut port, now, &bytes, &what);
            }
        }
    }
}
