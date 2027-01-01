// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_io::range::hardware;
use bf_io::range::nooploop::Nooploop;
use bf_io::range::{DeviceInfo, HARDWARE_FAILURE, NO_NEW_DATA, OUT_OF_RANGE};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::{assert_bytes, Pipe, PORT, UART};

/// C-Funktionen des Treibers. `nooploopDetect` ist global und eindeutig, der blanke
/// Name genügt; die anderen brauchen den Dateinamen dazu.
const UPDATE: &str = "rangefinder_nooploop.c:nooploopUpdate";
const READ: &str = "rangefinder_nooploop.c:nooploopGetDistance";
const DETECT: &str = "nooploopDetect";

/// C: `NOOPLOOP_FRAME_SYNC_BYTE_0`/`_1` (rangefinder_nooploop.c:41-42)
const SYNC0: u8 = 0x57;
const SYNC1: u8 = 0x00;
/// C: `NOOPLOOP_FRAME_LENGTH` (rangefinder_nooploop.c:43)
const FRAME_LEN: usize = 16;

/// Die sechs Nooploop-Sensoren. C: `devInfos` (rangefinder_nooploop.c:70)
const SENSORS: [u8; 6] = [
    hardware::NOOPLOOP_F2,
    hardware::NOOPLOOP_F2P,
    hardware::NOOPLOOP_F2PH,
    hardware::NOOPLOOP_F,
    hardware::NOOPLOOP_FP,
    hardware::NOOPLOOP_F2MINI,
];

/// Die ersten Felder von `rangefinderDev_t` (drivers/rangefinder/rangefinder.h:40-46).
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

/// Bootet beide Seiten mit Sensor `hw`. Der Treiber sendet nichts, auf keiner Seite.
fn boot_both(hw: u8) -> (Fc, Nooploop, Pipe) {
    let (fc, sent) = boot_lidar(hw);
    assert!(sent.is_empty(), "C sendet beim Start von Sensor {hw} Bytes");
    let port = Pipe::default();
    let sensor = Nooploop::new(hw).expect("Nooploop-Sensor");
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

/// Ein Schritt auf beiden Seiten zur gleichen Zeit mit denselben Bytes:
/// Messwert und gesendete Bytes müssen übereinstimmen. Liefert den Messwert.
fn compare_step(
    fc: &Fc,
    sensor: &mut Nooploop,
    port: &mut Pipe,
    now_ms: u32,
    rx: &[u8],
    what: &str,
) -> i32 {
    let (c_value, c_sent) = lidar_step(fc, now_ms, rx);
    port.rx.extend(rx.iter().copied());
    sensor.update(now_ms, port);
    let r_value = sensor.take_distance();
    assert_eq!(r_value, c_value, "{what}: Messwert");
    let r_sent = std::mem::take(&mut port.tx);
    assert_bytes(&r_sent, &c_sent, what);
    r_value
}

/// Nutzbytes eines Rahmens (Bytes 0 bis 14): Sync-Bytes, sechs reservierte Bytes,
/// Abstand in mm als 24-Bit-Zahl mit Vorzeichen little-endian (Bytes 8-10), Status
/// (Byte 11), drei Bytes Signalstärke/reserviert.
/// C: Rahmenformat in rangefinder_nooploop.c:45-52.
fn content(distance_mm: i32, status: u8, reserved: [u8; 6], tail: [u8; 3]) -> [u8; 15] {
    let d = distance_mm.to_le_bytes();
    let mut c = [0u8; 15];
    c[0] = SYNC0;
    c[1] = SYNC1;
    c[2..8].copy_from_slice(&reserved);
    c[8..11].copy_from_slice(&d[..3]);
    c[11] = status;
    c[12..15].copy_from_slice(&tail);
    c
}

/// Rahmen auf der Leitung: Nutzbytes plus Prüfsumme, die Summe der Bytes 0 bis 14.
/// C: `nooploopProcessFrame` (rangefinder_nooploop.c:122-129).
fn wire_frame(content: [u8; 15]) -> [u8; FRAME_LEN] {
    let mut frame = [0u8; FRAME_LEN];
    frame[..15].copy_from_slice(&content);
    frame[15] = content.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    frame
}

/// Die Angaben, die `nooploopDetect` in C am Gerät setzt (rangefinder_nooploop.c:250-254):
/// `delayMs` = `NOOPLOOP_TASK_PERIOD_MS`, `maxRangeCm` = `rangeMax`, beide Winkel 900.
fn expected_info(hw: u8) -> DeviceInfo {
    let max_range_cm = match hw {
        hardware::NOOPLOOP_F2 => 500,
        hardware::NOOPLOOP_F2P => 1700,
        hardware::NOOPLOOP_F2PH => 3300,
        hardware::NOOPLOOP_F => 1000,
        hardware::NOOPLOOP_FP => 1700,
        hardware::NOOPLOOP_F2MINI => 500,
        _ => unreachable!("kein Nooploop-Sensor"),
    };
    DeviceInfo {
        delay_ms: 10,
        max_range_cm,
        cone: 900,
        cone_extended: 900,
    }
}

/// Obergrenze des Messbereichs in mm. C: `rangeMax * 10` (rangefinder_nooploop.c:138).
fn range_max_mm(hw: u8) -> i32 {
    i32::from(expected_info(hw).max_range_cm) * 10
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

/// Was `nooploopProcessFrame` für diese Bytes liefern muss (rangefinder_nooploop.c:120-150):
/// negative Abstände, Bereichsverletzungen und Status 0xFF sind ausserhalb des
/// Messbereichs, sonst mm durch 10 (cm).
fn expected_distance(hw: u8, distance_mm: i32, status: u8) -> i32 {
    if distance_mm < 0 || distance_mm < 20 || distance_mm > range_max_mm(hw) || status == 0xFF {
        OUT_OF_RANGE
    } else {
        distance_mm / 10
    }
}

/// Nummern 0 bis 20: nur 9 bis 14 sind Nooploop-Sensoren. Geräte-Angaben und
/// Startbytes stimmen mit C überein, alle anderen Nummern liefern `None` wie C `false`.
#[test]
fn detect() {
    let (fc, _) = boot_lidar(hardware::NOOPLOOP_F2);
    // SAFETY: Signatur aus rangefinder_nooploop.c:233; der Typ ist ein Byte
    // (-fshort-enums). Aufgerufen wird der Zeiger nur mit Nicht-Nooploop-Typen:
    // `findInfo` bricht ab, bevor `dev` oder der Port berührt werden (:235-238).
    let c_detect = unsafe { fc.func::<extern "C" fn(*mut std::ffi::c_void, u8) -> bool>(DETECT) };
    for hw in 0..=20u8 {
        if SENSORS.contains(&hw) {
            continue;
        }
        assert!(
            Nooploop::new(hw).is_none(),
            "Rust hält {hw} für einen Nooploop-Sensor"
        );
        assert!(
            !c_detect(std::ptr::null_mut(), hw),
            "C hält {hw} für einen Nooploop-Sensor"
        );
    }
    for hw in SENSORS {
        let (fc, sensor, _port) = boot_both(hw);
        assert_eq!(sensor.info(), expected_info(hw), "Angaben Sensor {hw}");
        assert_eq!(
            sensor.info(),
            c_dev_info(&fc),
            "Angaben Sensor {hw} gegen C"
        );
    }
}

/// Abstände an den Grenzen mit Status 0, 1, 254 und 255: Rust über die Schnittstelle,
/// C über denselben Ablauf (`nooploopUpdate` und `nooploopGetDistance`) mit denselben
/// Bytes. Grenze unten ist 20 mm (`rangeMin` 2 cm), oben `rangeMax * 10` je Sensor.
#[test]
fn distance_matrix() {
    for hw in SENSORS {
        let (fc, mut sensor, mut port) = boot_both(hw);
        let start = (fc.time() / 1000) as u32;
        let max_mm = range_max_mm(hw);
        let distances: [i32; 8] = [-1, 0, 19, 20, 29, max_mm, max_mm + 1, 8_388_607];
        for (i, &distance) in distances.iter().enumerate() {
            for status in [0u8, 1, 254, 255] {
                let frame = wire_frame(content(distance, status, [0; 6], [0; 3]));
                // Alle Rahmen haben eine gültige Prüfsumme und frisch den Zeitgeber,
                // auch die ausserhalb des Messbereichs (rangefinder_nooploop.c:197-201).
                let now = start.wrapping_add(1 + i as u32 * 10);
                let what = format!("Sensor {hw}, Abstand {distance} mm, Status {status}");
                let value = compare_step(&fc, &mut sensor, &mut port, now, &frame, &what);
                assert_eq!(
                    value,
                    expected_distance(hw, distance, status),
                    "{what}: erwartet"
                );
            }
        }
    }
}

/// Falsche Prüfsumme: kein neuer Messwert, der letzte bleibt stehen — auf beiden
/// Seiten gleich. Der gültige Rahmen vorher entspricht `lidar_nooploop_answers`
/// in c_side.rs (crates/bf-io/tests/c_side.rs:822).
#[test]
fn wrong_checksum() {
    for hw in SENSORS {
        let (fc, mut sensor, mut port) = boot_both(hw);
        let start = (fc.time() / 1000) as u32;
        // Abstand 1000 mm = 100 cm, Status 0: für alle sechs Sensoren gültig.
        let good = wire_frame(content(1000, 0, [0; 6], [0; 3]));
        let value = compare_step(
            &fc,
            &mut sensor,
            &mut port,
            start + 1,
            &good,
            "gültiger Rahmen",
        );
        assert_eq!(value, 100, "Sensor {hw} nach gültigem Rahmen");
        // Falsche Prüfsumme: der Rahmen zählt nicht als empfangen, es gibt nichts Neues.
        let mut bad = good;
        bad[15] = bad[15].wrapping_add(1);
        let value = compare_step(
            &fc,
            &mut sensor,
            &mut port,
            start + 2,
            &bad,
            "falsche Prüfsumme",
        );
        assert_eq!(value, NO_NEW_DATA, "Sensor {hw}: falsche Prüfsumme");
        // Ein weiterer gültiger Rahmen liefert wieder einen Messwert.
        let value = compare_step(
            &fc,
            &mut sensor,
            &mut port,
            start + 3,
            &good,
            "Erholung nach falscher Prüfsumme",
        );
        assert_eq!(value, 100, "Sensor {hw}: Messwert nach Erholung");
    }
}

/// Rahmen in Stücken von 1 bis 16 Bytes, mit Müll und `57 57 00` davor. Das Präfix
/// beginnt in C einen Rahmen beim zweiten `0x57` (rangefinder_nooploop.c:180-191),
/// der den folgenden Rahmen verschluckt; beide Seiten müssen denselben Verlust zeigen.
#[test]
fn fragmented_frames() {
    let mut rng = Rng::new(3);
    for hw in SENSORS {
        for chunk in 1..=FRAME_LEN {
            let (fc, mut sensor, mut port) = boot_both(hw);
            let start = (fc.time() / 1000) as u32;
            let mut stream = Vec::new();
            // Müll ohne Sync-Bytes (weder 0x57 noch 0x00)
            for _ in 0..(1 + rng.next_u32() % 4) {
                stream.push(1 + (rng.next_u32() % 0x56) as u8);
            }
            stream.extend([SYNC0, SYNC0, SYNC1]);
            // Erster Rahmen: wird vom Präfix verschluckt (Prüfsumme stimmt nicht).
            stream.extend(wire_frame(content(1000, 0, [0; 6], [0; 3])).iter().copied());
            for _ in 0..(1 + rng.next_u32() % 4) {
                stream.push(1 + (rng.next_u32() % 0x56) as u8);
            }
            // Zweiter Rahmen kommt unverstümmelt an (Abstand 2000 mm = 200 cm).
            stream.extend(wire_frame(content(2000, 0, [0; 6], [0; 3])).iter().copied());
            // Stückweise an beide Seiten; die Zeit schreitet je Stück um 10 ms fort.
            let mut now = start;
            let mut values = Vec::new();
            for (i, piece) in stream.chunks(chunk).enumerate() {
                now = now.wrapping_add(10);
                let what = format!("Sensor {hw}, Stücklänge {chunk}, Teil {i}");
                values.push(compare_step(&fc, &mut sensor, &mut port, now, piece, &what));
            }
            // Der verschluckte erste Rahmen liefert nichts; der zweite kommt genau
            // einmal mit 200 cm an, und jeder Wert kommt nur einmal.
            assert_eq!(
                values.iter().filter(|&&v| v == 200).count(),
                1,
                "Sensor {hw}, Stücklänge {chunk}: Messwert 200 cm"
            );
            assert_eq!(
                sensor.take_distance(),
                NO_NEW_DATA,
                "Sensor {hw}, Stücklänge {chunk}: kein doppelter Messwert"
            );
        }
    }
}

/// Ein Ausfall über 1 s in Schritten von 10 ms, mit (`with_frame`) und ohne
/// vorherigen Rahmen: die Zeitpunkte von `HARDWARE_FAILURE` müssen auf beiden
/// Seiten gleich sein, danach erholt sich der Sensor mit dem nächsten Rahmen.
fn failure_run(hw: u8, with_frame: bool) {
    let (fc, mut sensor, mut port) = boot_both(hw);
    let start = (fc.time() / 1000) as u32;
    let frame = wire_frame(content(1000, 0, [0; 6], [0; 3]));
    let mut now = start;
    if with_frame {
        now = start.wrapping_add(1);
        let value = compare_step(
            &fc,
            &mut sensor,
            &mut port,
            now,
            &frame,
            "Rahmen vor dem Ausfall",
        );
        assert_eq!(value, 100, "Sensor {hw}: Messwert vor dem Ausfall");
        now = now.wrapping_add(1);
    }
    let mut c_times = Vec::new();
    let mut r_times = Vec::new();
    for k in 0..=100u32 {
        let t = now.wrapping_add(k * 10);
        let what = format!("Sensor {hw}, mit Rahmen {with_frame}, Schritt {k}");
        let (c_value, c_sent) = lidar_step(&fc, t, &[]);
        if c_value == HARDWARE_FAILURE {
            c_times.push(t);
        }
        sensor.update(t, &mut port);
        let r_value = sensor.take_distance();
        if r_value == HARDWARE_FAILURE {
            r_times.push(t);
        }
        assert_eq!(r_value, c_value, "{what}: Messwert");
        let r_sent = std::mem::take(&mut port.tx);
        assert_bytes(&r_sent, &c_sent, &what);
    }
    assert!(
        !c_times.is_empty(),
        "Sensor {hw}, mit Rahmen {with_frame}: kein Ausfall beobachtet"
    );
    assert_eq!(
        r_times, c_times,
        "Sensor {hw}, mit Rahmen {with_frame}: Zeitpunkte von HARDWARE_FAILURE"
    );
    // Erholung: ein gültiger Rahmen liefert wieder einen Messwert.
    let t = now.wrapping_add(1010);
    let value = compare_step(&fc, &mut sensor, &mut port, t, &frame, "Erholung");
    assert_eq!(
        value, 100,
        "Sensor {hw}, mit Rahmen {with_frame}: Messwert nach der Erholung"
    );
}

/// Ausfall mit und ohne vorherigen Rahmen für alle sechs Sensoren.
#[test]
fn failure_and_recovery() {
    for hw in SENSORS {
        failure_run(hw, false);
        failure_run(hw, true);
    }
}

/// Zufällige Nutzbytes; der Abstand liegt abwechselnd um die Grenzen (0 bis 40 mm,
/// um das Sensormaximum) und über dem ganzen 24-Bit-Bereich mit Vorzeichen.
fn random_content(rng: &mut Rng, hw: u8) -> [u8; 15] {
    let max_mm = range_max_mm(hw);
    let distance = match rng.next_u32() % 4 {
        0 => (rng.next_u32() % 41) as i32,
        1 => max_mm - 20 + (rng.next_u32() % 41) as i32,
        2 => (rng.next_u32() % 0x80_0000) as i32,
        _ => (rng.next_u32() % 0x100_0000) as i32 - 0x80_0000,
    };
    content(
        distance,
        rng.next_u32() as u8,
        core::array::from_fn(|_| rng.next_u32() as u8),
        core::array::from_fn(|_| rng.next_u32() as u8),
    )
}

/// 300 zufällige Abläufe je Sensor zu 100 Schritten aus richtigen, falschen und
/// abgeschnittenen Rahmen und Pausen von 0 bis 600 ms.
#[test]
fn random_runs() {
    let mut rng = Rng::new(1);
    for hw in SENSORS {
        for run in 0..300 {
            let (fc, mut sensor, mut port) = boot_both(hw);
            let mut now = (fc.time() / 1000) as u32;
            for i in 0..100 {
                // Pause von 0 bis 600 ms
                now = now.wrapping_add(rng.next_u32() % 601);
                let bytes: Vec<u8> = match rng.next_u32() % 4 {
                    // richtiger Rahmen
                    0 => wire_frame(random_content(&mut rng, hw)).to_vec(),
                    // falscher Rahmen: Prüfsumme garantiert verkehrt
                    1 => {
                        let mut f = wire_frame(random_content(&mut rng, hw));
                        f[15] = f[15].wrapping_add(1 + (rng.next_u32() % 255) as u8);
                        f.to_vec()
                    }
                    // abgeschnittener Rahmen: 1 bis 15 der 16 Bytes
                    2 => {
                        let f = wire_frame(random_content(&mut rng, hw));
                        let keep = 1 + (rng.next_u32() % 15) as usize;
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
