// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::{ControlRateProfiles, PidProfiles, SystemConfig, TelemetryConfig};
use bf_config::pg::Config;
use bf_config::validate_rx::{FEATURE_ESC_SENSOR, FEATURE_GPS};
use bf_io::data::{sensors, FlightData};
use bf_io::telemetry::smartport::{Payload, Receiver, SmartPort, Tuning};
use bf_oracle::Rng;
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;
use common::{apply, assert_bytes, boot_telemetry, random_data, Pipe, PORT};

/// `Tuning` aus den Profilen, die C beim Start aktiviert (`activateConfig`):
/// die Reglerwerte in der Reihenfolge Roll, Pitch, Yaw (`PID_ROLL`..`PID_YAW`,
/// `FD_ROLL`..`FD_YAW`).
fn tuning(cfg: &Config) -> Tuning {
    let sys = cfg.get::<SystemConfig>();
    let pid = cfg.get_at::<PidProfiles>(usize::from(sys.pidProfileIndex));
    let rate = cfg.get_at::<ControlRateProfiles>(usize::from(sys.activeRateProfile));
    Tuning {
        p: [pid.pid_0_P, pid.pid_1_P, pid.pid_2_P],
        i: [pid.pid_0_I, pid.pid_1_I, pid.pid_2_I],
        d: [pid.pid_0_D, pid.pid_1_D, pid.pid_2_D],
        rates: rate.rates,
    }
}

/// Legt die Messwertliste in C neu fest: `initSmartPortSensors` liest den
/// Flugzustand nur beim Start, genau wie `SmartPort::new`.
fn restart_c(fc: &Fc, d: &FlightData) {
    apply(fc, d);
    fc.write("smartport.c:telemetryState", 0u8);
    fc.call("initSmartPortTelemetry");
}

#[test]
fn matches_c() {
    let mut rng = Rng::new(1);
    let mut queries = 0u32;
    for run in 0..30u32 {
        // Bit 3 (MODE) bleibt immer eingeschaltet; ohne T1/T2 wäre die Liste
        // leer und C suchte hinter ihrem Ende (F-048).
        let disabled = rng.next_u32() & !(1 << 3);
        let (fc, cfg) = boot_telemetry(4, |c| {
            let t = c.get_mut::<TelemetryConfig>();
            t.disabledSensors = disabled;
            t.report_cell_voltage = (run & 1) as u8;
            t.pidValuesAsTelemetry = ((run >> 1) & 1) as u8;
        });
        let tcfg = *cfg.get::<TelemetryConfig>();
        let tune = tuning(&cfg);
        // features und sensors legt der Start fest und behält sie im Lauf bei,
        // weil die Liste in C nur beim Start entsteht.
        let mut d = random_data(&mut rng);
        if run % 4 == 3 {
            // Nur ohne GPS erscheinen die Reglerwerte in T2.
            d.features &= !FEATURE_GPS;
            d.sensors &= !sensors::GPS;
        }
        let (features, sensors) = (d.features, d.sensors);
        restart_c(&fc, &d);
        let mut rust = SmartPort::new(&d, &tcfg);
        let mut port = Pipe::default();
        for i in 0..2000u32 {
            if i % 10 == 0 {
                d = random_data(&mut rng);
                d.features = features;
                d.sensors = sensors;
                // random_data leitet das aus seinen eigenen features ab
                d.esc.enabled = u8::from(d.features & FEATURE_ESC_SENSOR != 0);
                apply(&fc, &d);
            }
            // Eingang 7E 1B, dann handleSmartPortTelemetry
            fc.serial_rx(PORT, &[0x7E, 0x1B]);
            port.rx.extend([0x7E, 0x1B]);
            fc.set_time(1_000_000 + u64::from(queries) * 12_000);
            fc.call("handleSmartPortTelemetry");
            rust.process(&d, &tcfg, &tune, &mut port);
            let rust_bytes = std::mem::take(&mut port.tx);
            let c_bytes = fc.serial_tx(PORT);
            assert!(
                !c_bytes.is_empty(),
                "Lauf {run}, Abfrage {i}: C antwortet nicht"
            );
            assert_eq!(c_bytes[0], 0x10, "Lauf {run}, Abfrage {i}: {c_bytes:02x?}");
            assert_bytes(&rust_bytes, &c_bytes, &format!("Lauf {run}, Abfrage {i}"));
            queries += 1;
        }
    }
    assert_eq!(queries, 60_000);
}

/// Ein Byte, aus dem kein MSP-Rahmen (Kennung 0x30/0x31) entstehen darf:
/// MSP über Telemetrie ist nicht Bestandteil dieser Aufgabe und C würde
/// solche Rahmen auswerten, Rust nicht.
fn safe_byte(rng: &mut Rng) -> u8 {
    loop {
        let b = rng.next_u32() as u8;
        if b != 0x30 && b != 0x31 {
            return b;
        }
    }
}

/// Fremde Sensor-Kennung: weder die eigene (0x1B) noch 0x0D (Rahmenbeginn),
/// 0x7E (Rahmenanfang) oder 0x7D (bliebe das Masking am Pufferende stehen).
fn foreign_id(rng: &mut Rng) -> u8 {
    loop {
        let b = safe_byte(rng);
        if b != 0x1B && b != 0x0D && b != 0x7E && b != 0x7D {
            return b;
        }
    }
}

/// Füllbytes mit 7D-Maskierung. Auf 0x7D folgt sofort ein Partner, der weder
/// 0x7D/0x7E ist (sonst bliebe das Masking stehen) noch 0x10/0x11 (ergäbe
/// entstopft 0x30/0x31).
fn filler(rng: &mut Rng, out: &mut Vec<u8>, n: usize) {
    for _ in 0..n {
        let b = safe_byte(rng);
        out.push(b);
        if b == 0x7D {
            loop {
                let p = safe_byte(rng);
                if p != 0x7D && p != 0x7E && p != 0x10 && p != 0x11 {
                    out.push(p);
                    break;
                }
            }
        }
    }
}

/// Rahmen der Kennung 0x0D mit sieben Datenbytes und Prüfsummenbyte.
/// `ok` wählt eine Prüfsumme, die der Empfänger annimmt (die einmalige
/// Faltung ergibt 0xFF), sonst eine, die er verwirft. Die Kennung ist nie
/// 0x30/0x31.
fn sensor_frame(rng: &mut Rng, ok: bool) -> Vec<u8> {
    let mut data = [0u8; 7];
    rng.bytes(&mut data);
    while data[0] == 0x30 || data[0] == 0x31 {
        rng.bytes(&mut data[..1]);
    }
    let sum = data.iter().fold(0u16, |a, &b| a.wrapping_add(u16::from(b)));
    // Der Empfang faltet genau einmal, nicht in einer Schleife.
    let fold = |s: u16| (s & 0xFF) + (s >> 8);
    let crc = (0..=255u16)
        .map(|c| c as u8)
        .find(|&c| (fold(sum.wrapping_add(u16::from(c))) == 0xFF) == ok)
        .expect("Prüfsummenbyte");
    let mut out = vec![0x7E, 0x0D];
    for &b in data.iter().chain([crc].iter()) {
        if b == 0x7D || b == 0x7E {
            out.push(0x7D);
            out.push(b ^ 0x20);
        } else {
            out.push(b);
        }
    }
    out
}

#[test]
fn random_input_matches_c() {
    let mut rng = Rng::new(2);
    let (fc, cfg) = boot_telemetry(4, |c| {
        c.get_mut::<TelemetryConfig>().disabledSensors = 0;
    });
    let tcfg = *cfg.get::<TelemetryConfig>();
    let tune = tuning(&cfg);
    let mut d = random_data(&mut rng);
    restart_c(&fc, &d);
    let mut rust = SmartPort::new(&d, &tcfg);
    let mut port = Pipe::default();
    let mut answers = 0usize;
    for n in 0..2000u32 {
        if n % 10 == 0 {
            d = random_data(&mut rng);
            apply(&fc, &d);
        }
        let mut input = Vec::new();
        match rng.next_u32() % 7 {
            0 => input.extend([0x7E, foreign_id(&mut rng)]),
            1 => input.extend([0x7E, 0x1B]),
            2 => input.extend(sensor_frame(&mut rng, true)),
            3 => input.extend(sensor_frame(&mut rng, false)),
            4 => {
                let n = 1 + (rng.next_u32() % 8) as usize;
                filler(&mut rng, &mut input, n);
            }
            5 => {
                // Rahmenbeginn 0x0D, dann zufällige Daten
                input.extend([0x7E, 0x0D]);
                let n = 1 + (rng.next_u32() % 8) as usize;
                filler(&mut rng, &mut input, n);
            }
            _ => {
                // Ein Byte hinter 1B schon im Puffer: keine Sendeerlaubnis
                input.extend([0x7E, 0x1B, foreign_id(&mut rng)]);
            }
        }
        fc.serial_rx(PORT, &input);
        port.rx.extend(input);
        fc.set_time(2_000_000 + u64::from(n) * 12_000);
        fc.call("handleSmartPortTelemetry");
        rust.process(&d, &tcfg, &tune, &mut port);
        let rust_bytes = std::mem::take(&mut port.tx);
        let c_bytes = fc.serial_tx(PORT);
        assert_bytes(&rust_bytes, &c_bytes, &format!("Aufruf {n}"));
        answers += c_bytes.len();
    }
    assert!(answers > 0, "auf die eigene Kennung kam keine Antwort");
}

/// Ein Byte hinter `1B` schon im Puffer: `readyToSend` ist falsch, also
/// gibt es keine Sendeerlaubnis und keine Antwort.
#[test]
fn byte_behind_id_blocks_answer() {
    let mut rng = Rng::new(3);
    let (fc, cfg) = boot_telemetry(4, |c| {
        c.get_mut::<TelemetryConfig>().disabledSensors = 0;
    });
    let tcfg = *cfg.get::<TelemetryConfig>();
    let tune = tuning(&cfg);
    let d = random_data(&mut rng);
    restart_c(&fc, &d);
    let mut rust = SmartPort::new(&d, &tcfg);
    let mut port = Pipe::default();

    fc.serial_rx(PORT, &[0x7E, 0x1B, 0x00]);
    port.rx.extend([0x7E, 0x1B, 0x00]);
    fc.set_time(1_000_000);
    fc.call("handleSmartPortTelemetry");
    rust.process(&d, &tcfg, &tune, &mut port);
    assert!(port.tx.is_empty(), "Rust antwortet trotz wartendem Byte");
    assert!(
        fc.serial_tx(PORT).is_empty(),
        "C antwortet trotz wartendem Byte"
    );

    // Ohne das Byte dahinter antworten beide Seiten gleich.
    fc.serial_rx(PORT, &[0x7E, 0x1B]);
    port.rx.extend([0x7E, 0x1B]);
    fc.set_time(1_012_000);
    fc.call("handleSmartPortTelemetry");
    rust.process(&d, &tcfg, &tune, &mut port);
    let rust_bytes = std::mem::take(&mut port.tx);
    let c_bytes = fc.serial_tx(PORT);
    assert!(!c_bytes.is_empty(), "C antwortet nicht auf 7E 1B");
    assert_bytes(&rust_bytes, &c_bytes, "Antwort ohne wartendes Byte");
}

/// C-FIX(F-048): Bei leerer Liste liest C hinter dem Tabellenende und
/// sendet Zufälliges; Rust sendet nichts.
#[test]
fn empty_list_sends_nothing() {
    let mut cfg = test_config();
    cfg.get_mut::<TelemetryConfig>().disabledSensors = !0;
    let tcfg = *cfg.get::<TelemetryConfig>();
    // ohne GPS und ohne konfigurierten Akku
    let d = FlightData::default();
    let mut rust = SmartPort::new(&d, &tcfg);
    assert!(rust.next(&d, &tcfg, &Tuning::default()).is_none());
}

static LINE_FREE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
extern "C" fn line_free() -> bool {
    LINE_FREE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Jedes Byte einzeln in beide Empfänger, mit und ohne Prüfsumme (F.Port). Die Bytes stammen vorwiegend aus dem
/// Rahmenaufbau, damit Maskierung, Abbruch und Prüfsumme oft vorkommen.
#[test]
fn receiver_matches_c_byte_by_byte() {
    type Receive = extern "C" fn(u16, *mut bool, extern "C" fn() -> bool, bool) -> *const Payload;
    let mut rng = Rng::new(9);
    for use_checksum in [true, false] {
        let fc = Fc::full();
        // SAFETY: Signatur aus src/main/telemetry/smartport.h
        let receive = unsafe { fc.func::<Receive>("smartPortDataReceive") };
        let mut rust = Receiver::default();
        let (mut frames, mut slots) = (0, 0);
        for n in 0..60_000 {
            let input = match rng.next_u32() % 8 {
                0 => vec![0x7E, 0x1B],
                1 | 2 => sensor_frame(&mut rng, true),
                3 => sensor_frame(&mut rng, false),
                4 => vec![0x7E, 0x0D, 0x7D],
                5 => vec![0x7D],
                6 => vec![0x7E, 0x1B, 0x0D, rng.next_u32() as u8],
                _ => vec![rng.next_u32() as u8],
            };
            for byte in input {
                let free = !rng.next_u32().is_multiple_of(4);
                LINE_FREE.store(free, std::sync::atomic::Ordering::Relaxed);
                let before = rng.next_u32() & 1 == 0;
                let mut clear = before;
                let frame = receive(byte.into(), &mut clear, line_free, use_checksum);
                // SAFETY: C liefert NULL oder den statischen Puffer.
                let frame = unsafe { frame.as_ref() }.copied();
                let (changed, got) = rust.push(byte, free, use_checksum);
                assert_eq!(
                    (changed.unwrap_or(before), got),
                    (clear, frame),
                    "{n}: {byte:02x}"
                );
                frames += u32::from(frame.is_some());
                slots += u32::from(changed == Some(true));
            }
        }
        assert!(frames > 5_000 && slots > 1_000, "{frames} {slots}");
    }
}
